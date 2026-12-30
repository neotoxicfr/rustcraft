//! Minecart movement, "old" behavior of game 26.3 (world without the
//! `minecart_improvements` experiment): gravity, rail following (slopes, junctions, propulsion
//! and stop rails), leaving the rail with collisions, slowdown, rotation and flipping,
//! pushes between minecarts and boarding of mobs, fluids, lava. What also serves the improved
//! behaviour (`super::improved`) reads `cart_improved`.

use rc_data::PropKey;
use rc_physics::collide;

use super::improved::PastTrack;
use super::{CKind, Cart};
use crate::blocks::rules::BlockReader;
use crate::inside_blocks::{Crossed, Move};
use crate::mobs::aquatic::splash::{Splash, sound_speed};
use crate::mobs::mob::Passenger;
use crate::mobs::mth::{atan2, wrap};
use crate::mobs::recent::vibration::Src;
use crate::server::Server;

/// Shape of a rail and its two exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    NorthSouth,
    EastWest,
    AscendingEast,
    AscendingWest,
    AscendingNorth,
    AscendingSouth,
    SouthEast,
    SouthWest,
    NorthWest,
    NorthEast,
}

impl Shape {
    fn parse(s: &str) -> Option<Shape> {
        Some(match s {
            "north_south" => Shape::NorthSouth,
            "east_west" => Shape::EastWest,
            "ascending_east" => Shape::AscendingEast,
            "ascending_west" => Shape::AscendingWest,
            "ascending_north" => Shape::AscendingNorth,
            "ascending_south" => Shape::AscendingSouth,
            "south_east" => Shape::SouthEast,
            "south_west" => Shape::SouthWest,
            "north_west" => Shape::NorthWest,
            "north_east" => Shape::NorthEast,
            _ => return None,
        })
    }

    pub(crate) fn is_slope(self) -> bool {
        matches!(self, Shape::AscendingEast | Shape::AscendingWest | Shape::AscendingNorth | Shape::AscendingSouth)
    }

    /// The two exits (x, y, z) of the rail.
    pub(crate) fn exits(self) -> ([i32; 3], [i32; 3]) {
        const W: [i32; 3] = [-1, 0, 0];
        const E: [i32; 3] = [1, 0, 0];
        const N: [i32; 3] = [0, 0, -1];
        const S: [i32; 3] = [0, 0, 1];
        let below = |v: [i32; 3]| [v[0], v[1] - 1, v[2]];
        match self {
            Shape::NorthSouth => (N, S),
            Shape::EastWest => (W, E),
            Shape::AscendingEast => (below(W), E),
            Shape::AscendingWest => (W, below(E)),
            Shape::AscendingNorth => (N, below(S)),
            Shape::AscendingSouth => (below(N), S),
            Shape::SouthEast => (S, E),
            Shape::SouthWest => (S, W),
            Shape::NorthWest => (N, W),
            Shape::NorthEast => (N, E),
        }
    }
}

/// One entry per cell a vehicle touches, kept in place: 18 at most (a boat, 3 × 2 × 3).
type PerCell<T> = smallvec::SmallVec<[T; 18]>;

pub(super) fn l2(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

pub(super) fn hdist(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[2] * v[2]).sqrt()
}

/// Equality within a tolerance (difference under 1e-5).
fn equal(a: f64, b: f64) -> bool {
    (b - a).abs() < 1.0e-5
}

/// What the blocks and fluids reached at one step of the way do once the whole way is walked.
#[derive(Default)]
struct StepEffects {
    freeze: bool,
    /// Damage of each fire.
    fires: PerCell<f32>,
    /// Lava cells and lava cauldrons.
    lava: i32,
    /// Water puts the fire out.
    water: bool,
    /// Cauldrons and powder snow (`true`) that put it out at their expense.
    quench: PerCell<([i32; 3], bool)>,
}

/// Cells whose blocks act on `c`, each with the part of the way that crosses it: those of its box
/// where it stands (x, y, z order), or those crossed on `path`, again for each segment that does.
fn crossed_cells(c: &Cart, path: &[Move]) -> PerCell<Crossed> {
    let mut cells = PerCell::new();
    if path.is_empty() {
        let b = c.bbox().deflate(1.0e-5);
        let lo = b.min.map(|v| v.floor() as i32);
        let hi = b.max.map(|v| v.floor() as i32);
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                cells.extend((lo[2]..=hi[2]).map(|z| ([x, y, z], c.pos, c.pos, 0)));
            }
        }
        return cells;
    }
    let mut seen = Vec::new();
    path.iter().for_each(|m| m.cells(c.width() / 2.0, c.height(), &mut seen));
    PerCell::from_vec(seen)
}

/// The segment of `c` between `from` and `to` reaches the bubble column cell `p`.
fn column_reached(c: &Cart, from: [f64; 3], to: [f64; 3], p: [i32; 3]) -> bool {
    let travel = std::array::from_fn(|i| to[i] - from[i]);
    let there = super::bbox_of(c.kind, to).deflate(1.0e-5);
    crate::blocks::bubble_column::column_entered_precisely(&there, travel, p)
}

impl Server {
    /// Rail (tag `rails` and shape property): its shape.
    pub(crate) fn rail_shape_at(&self, p: [i32; 3]) -> Option<Shape> {
        let st = self.st(p);
        if !self.btag_id(p, crate::tag_bits::TagId::Rails) {
            return None;
        }
        Shape::parse(self.view().get(st, PropKey::Shape)?)
    }

    /// The position of the current block or of the rail below: a rail just below counts (improved
    /// behavior: only one the cart stands on).
    pub(crate) fn cart_rail_pos(&self, pos: [f64; 3]) -> [i32; 3] {
        let (x, mut y, z) = (pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
        if self.minecart_improvements {
            let under = (pos[1] - 0.1 - f64::from(1.0e-5f32)).floor() as i32;
            return [x, if self.btag_id([x, under, z], crate::tag_bits::TagId::Rails) { under } else { y }, z];
        }
        if self.btag_id([x, y - 1, z], crate::tag_bits::TagId::Rails) {
            y -= 1;
        }
        [x, y, z]
    }

    /// Point of the rail under `(x, y, z)`, slope height included.
    pub(crate) fn cart_track_pos(&self, x: f64, y: f64, z: f64) -> Option<[f64; 3]> {
        let p = self.cart_rail_pos([x, y, z]);
        let shape = self.rail_shape_at(p)?;
        let (e0, e1) = shape.exits();
        let (xt, yt, zt) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        let x0 = xt + 0.5 + f64::from(e0[0]) * 0.5;
        let y0 = yt + 0.0625 + f64::from(e0[1]) * 0.5;
        let z0 = zt + 0.5 + f64::from(e0[2]) * 0.5;
        let x1 = xt + 0.5 + f64::from(e1[0]) * 0.5;
        let y1 = yt + 0.0625 + f64::from(e1[1]) * 0.5;
        let z1 = zt + 0.5 + f64::from(e1[2]) * 0.5;
        let xd = x1 - x0;
        let yd = (y1 - y0) * 2.0;
        let zd = z1 - z0;
        let progress = if xd == 0.0 {
            z - zt
        } else if zd == 0.0 {
            x - xt
        } else {
            ((x - x0) * xd + (z - z0) * zd) * 2.0
        };
        let mut ry = y0 + yd * progress;
        if yd < 0.0 {
            ry += 1.0;
        } else if yd > 0.0 {
            ry += 0.5;
        }
        Some([x0 + xd * progress, ry, z0 + zd * progress])
    }

    /// Redstone conductive block.
    fn cart_conductor(&self, p: [i32; 3]) -> bool {
        self.conducts(p)
    }

    /// Maximum speed whatever the kind: 0.4, 0.2 in water; improved behavior: the world's rule, in
    /// blocks per second, halved in water.
    pub(super) fn cart_base_max_speed(&self, c: &Cart) -> f64 {
        if self.minecart_improvements {
            return self.rule_int("minecraft:max_minecart_speed", 8) as f64 * if c.in_water { 0.5 } else { 1.0 } / 20.0;
        }
        if c.in_water { 0.2 } else { 0.4 }
    }

    /// Maximum speed: furnace × 0.5 (× 0.75 in water).
    pub(super) fn cart_max_speed(&self, c: &Cart) -> f64 {
        let base = self.cart_base_max_speed(c);
        match c.kind {
            CKind::Furnace if c.in_water => base * 0.75,
            CKind::Furnace => base * 0.5,
            _ => base,
        }
    }

    /// One minecart tick (then that of the kind); a boat has its own (`crate::boat::physics`).
    /// Like the game's, it leaves the fire counter alone: only what puts a fire out resets it.
    pub(crate) fn cart_tick(&mut self, c: &mut Cart) {
        if c.kind.is_boat() {
            self.boat_tick(c);
            return;
        }
        c.consumed = false;
        if c.hurt_time > 0 {
            c.hurt_time -= 1;
        }
        if c.damage > 0.0 {
            c.damage -= 1.0;
        }
        c.sync_hurt();
        // Below the world: removed (the contents drop, like any destruction).
        if c.pos[1] < f64::from(self.dim.height.min_y - 64) {
            self.cart_discard(c);
            return;
        }
        if self.minecart_improvements {
            self.improved_cart_tick(c);
        } else {
            self.cart_behavior_tick(c);
        }
        // Removed during the movement (fall of a TNT minecart, break): the end of the tick
        // continues as in the game (fluids, lava, kind: second explosion possible).
        self.cart_fluids(c);
        if c.in_lava {
            // Setting on fire by lava then lava damage: fire of 15 s, 4 lava damage.
            c.fire = c.fire.max(300);
            self.cart_set_frozen(c, 0);
            self.cart_lava_hurt(c);
            c.fall_distance *= 0.5;
        }
        c.first_tick = false;
        self.cart_variant_tick(c);
    }

    /// The minecart tick on the server side.
    fn cart_behavior_tick(&mut self, c: &mut Cart) {
        if !c.no_gravity {
            c.vel[1] -= if c.in_water { 0.005 } else { 0.04 };
        }
        let bp = self.cart_rail_pos(c.pos);
        let shape = self.rail_shape_at(bp);
        c.on_rails = shape.is_some();
        if let Some(shape) = shape {
            self.cart_move_along_track(c, bp, shape);
            if self.bname(bp) == "minecraft:activator_rail" {
                let powered = self.view().get(self.st(bp), PropKey::Powered) == Some("true");
                self.cart_activate(c, powered);
            }
        } else {
            self.cart_come_off_track(c);
        }
        if c.removed {
            return;
        }
        self.cart_block_effects(c);
        c.pitch = 0.0;
        let xd = c.old_pos[0] - c.pos[0];
        let zd = c.old_pos[2] - c.pos[2];
        if xd * xd + zd * zd > 0.001 {
            c.yaw = (atan2(zd, xd) * 180.0 / std::f64::consts::PI) as f32;
            if c.flipped {
                c.yaw += 180.0;
            }
        }
        let rd = f64::from(wrap(c.yaw - c.yaw_o));
        if !(-170.0..170.0).contains(&rd) {
            c.yaw += 180.0;
            c.flipped = !c.flipped;
        }
        c.pitch %= 360.0;
        c.yaw %= 360.0;
        self.cart_push_and_pickup(c);
    }

    /// The movement of the minecart along the rail.
    fn cart_move_along_track(&mut self, c: &mut Cart, p: [i32; 3], shape: Shape) {
        c.fall_distance = 0.0;
        let (mut x, _, mut z) = (c.pos[0], c.pos[1], c.pos[2]);
        let old = self.cart_track_pos(c.pos[0], c.pos[1], c.pos[2]);
        let mut y = f64::from(p[1]);
        let (mut power, mut halt) = (false, false);
        if self.bname(p) == "minecraft:powered_rail" {
            power = self.view().get(self.st(p), PropKey::Powered) == Some("true");
            halt = !power;
        }
        let mut slide = 0.007_812_5;
        if c.in_water {
            slide *= 0.2;
        }
        match shape {
            Shape::AscendingEast => {
                c.vel[0] -= slide;
                y += 1.0;
            }
            Shape::AscendingWest => {
                c.vel[0] += slide;
                y += 1.0;
            }
            Shape::AscendingNorth => {
                c.vel[2] += slide;
                y += 1.0;
            }
            Shape::AscendingSouth => {
                c.vel[2] -= slide;
                y += 1.0;
            }
            _ => {}
        }
        let (e0, e1) = shape.exits();
        let mut xd = f64::from(e1[0] - e0[0]);
        let mut zd = f64::from(e1[2] - e0[2]);
        let length = (xd * xd + zd * zd).sqrt();
        if c.vel[0] * xd + c.vel[2] * zd < 0.0 {
            xd = -xd;
            zd = -zd;
        }
        let pow = hdist(c.vel).min(2.0);
        c.vel = [pow * xd / length, c.vel[1], pow * zd / length];
        // Player passenger: their movement intention restarts a nearly stopped minecart (read in
        // that player's own state: the keys and gaze of whoever is installed are not theirs).
        if let Some(&Passenger::Player(id)) = c.passengers.first() {
            let intent = self.on_player_by_id(id, |sv| sv.player_move_intent()).unwrap_or_default();
            if l2(intent) > 0.0 {
                let own = c.vel[0] * c.vel[0] + c.vel[2] * c.vel[2];
                if own < 0.01 {
                    c.vel[0] += intent[0] * 0.001;
                    c.vel[2] += intent[2] * 0.001;
                    halt = false;
                }
            }
        }
        if halt {
            if hdist(c.vel) < 0.03 {
                c.vel = [0.0; 3];
            } else {
                c.vel = [c.vel[0] * 0.5, 0.0, c.vel[2] * 0.5];
            }
        }
        let (px, pz) = (f64::from(p[0]), f64::from(p[2]));
        let x0 = px + 0.5 + f64::from(e0[0]) * 0.5;
        let z0 = pz + 0.5 + f64::from(e0[2]) * 0.5;
        let x1 = px + 0.5 + f64::from(e1[0]) * 0.5;
        let z1 = pz + 0.5 + f64::from(e1[2]) * 0.5;
        let xd = x1 - x0;
        let zd = z1 - z0;
        let progress = if xd == 0.0 {
            z - pz
        } else if zd == 0.0 {
            x - px
        } else {
            ((x - x0) * xd + (z - z0) * zd) * 2.0
        };
        x = x0 + xd * progress;
        z = z0 + zd * progress;
        c.pos = [x, y, z];
        let scale = if c.is_vehicle() { 0.75 } else { 1.0 };
        let max = self.cart_max_speed(c);
        let d = [(scale * c.vel[0]).clamp(-max, max), 0.0, (scale * c.vel[2]).clamp(-max, max)];
        self.cart_move(c, d);
        if c.removed {
            return;
        }
        let (fx, fz) = (c.pos[0].floor() as i32 - p[0], c.pos[2].floor() as i32 - p[2]);
        if e0[1] != 0 && fx == e0[0] && fz == e0[2] {
            c.pos[1] += f64::from(e0[1]);
        } else if e1[1] != 0 && fx == e1[0] && fz == e1[2] {
            c.pos[1] += f64::from(e1[1]);
        }
        c.vel = self.cart_natural_slowdown(c, c.vel);
        let new = self.cart_track_pos(c.pos[0], c.pos[1], c.pos[2]);
        if let (Some(n), Some(o)) = (new, old) {
            let speed = (o[1] - n[1]) * 0.05;
            let other = hdist(c.vel);
            if other > 0.0 {
                let k = (other + speed) / other;
                c.vel = [c.vel[0] * k, c.vel[1], c.vel[2] * k];
            }
            c.pos[1] = n[1];
        }
        let (xn, zn) = (c.pos[0].floor() as i32, c.pos[2].floor() as i32);
        if xn != p[0] || zn != p[2] {
            let other = hdist(c.vel);
            c.vel = [other * f64::from(xn - p[0]), c.vel[1], other * f64::from(zn - p[2])];
        }
        if power {
            let speed = hdist(c.vel);
            if speed > 0.01 {
                c.vel = [c.vel[0] + c.vel[0] / speed * 0.06, c.vel[1], c.vel[2] + c.vel[2] / speed * 0.06];
            } else {
                let (mut dx, mut dz) = (c.vel[0], c.vel[2]);
                match shape {
                    Shape::EastWest => {
                        if self.cart_conductor([p[0] - 1, p[1], p[2]]) {
                            dx = 0.02;
                        } else if self.cart_conductor([p[0] + 1, p[1], p[2]]) {
                            dx = -0.02;
                        }
                    }
                    Shape::NorthSouth => {
                        if self.cart_conductor([p[0], p[1], p[2] - 1]) {
                            dz = 0.02;
                        } else if self.cart_conductor([p[0], p[1], p[2] + 1]) {
                            dz = -0.02;
                        }
                    }
                    _ => return,
                }
                c.vel = [dx, c.vel[1], dz];
            }
        }
    }

    /// Bounded speed, braked on the ground, movement, drag in the air.
    pub(super) fn cart_come_off_track(&mut self, c: &mut Cart) {
        let max = self.cart_max_speed(c);
        c.vel = [c.vel[0].clamp(-max, max), c.vel[1], c.vel[2].clamp(-max, max)];
        if c.on_ground {
            c.vel = c.vel.map(|v| v * 0.5);
        }
        let d = c.vel;
        self.cart_move(c, d);
        if !c.on_ground {
            let drag = f64::from(0.95f32);
            c.vel = c.vel.map(|v| v * drag);
        }
    }

    /// Natural slowdown (of the kind) of the speed `v`.
    pub(super) fn cart_natural_slowdown(&mut self, c: &mut Cart, v: [f64; 3]) -> [f64; 3] {
        match c.kind {
            CKind::Chest | CKind::Hopper => {
                let mut keep = 0.98f32;
                if c.loot.is_none() {
                    let empty = 15 - self.cart_signal(c);
                    keep += empty as f32 * 0.001;
                }
                if c.in_water {
                    keep *= 0.95;
                }
                let k = f64::from(keep);
                [v[0] * k, 0.0, v[2] * k]
            }
            CKind::Furnace => {
                let nv = self.furnace_slowdown(c, v);
                self.base_slowdown(c, nv)
            }
            _ => self.base_slowdown(c, v),
        }
    }

    /// 0.997 occupied, 0.96 otherwise (improved behavior: 0.975); water × 0.95.
    pub(crate) fn base_slowdown(&self, c: &Cart, v: [f64; 3]) -> [f64; 3] {
        let empty = if self.minecart_improvements { 0.975 } else { 0.96 };
        let f = if c.is_vehicle() { 0.997 } else { empty };
        let mut n = [v[0] * f, 0.0, v[2] * f];
        if c.in_water {
            let w = f64::from(0.95f32);
            n = n.map(|x| x * w);
        }
        n
    }

    /// Fill signal of the container.
    pub(crate) fn cart_signal(&self, c: &Cart) -> i32 {
        if c.items.is_empty() {
            return 0;
        }
        let mut r = 0.0f32;
        for s in c.items.iter().flatten() {
            r += s.count as f32 / self.life.items.max_stack(s).max(1) as f32;
        }
        r /= c.items.len() as f32;
        (r * 14.0).floor() as i32 + i32::from(r > 0.0)
    }

    /// The movement of an entity with the collisions of a minecart, then effects of the blocks passed
    /// through (improved behavior: contacts with the entities instead, the blocks wait for its tick).
    pub(crate) fn cart_move(&mut self, c: &mut Cart, delta: [f64; 3]) {
        if self.cart_improved(c) {
            self.improved_move(c, delta, false);
            return;
        }
        let y = c.pos[1];
        self.cart_move_without_effects(c, delta);
        self.cart_effects_then_fall(c, c.pos[1] - y);
    }

    /// The effects of the blocks where `c` stands after a move that went `dy` up, then the fall of
    /// that move (a boat's own tick works out its fall).
    fn cart_effects_then_fall(&mut self, c: &mut Cart, dy: f64) {
        self.cart_block_effects(c);
        if c.removed || c.kind.is_boat() {
            return;
        }
        if dy < 0.0 {
            self.cart_crossed_by_fall(c, &[Move::straight(c.pos, c.pos)]);
        }
        self.cart_falls(c, dy);
    }

    /// What the movements `moves` of `c` crossed that acts on its fall.
    fn cart_crossed_by_fall(&mut self, c: &mut Cart, moves: &[Move]) {
        let kind = c.kind;
        let crossed = self.crossed_by_fall(moves, |p| super::bbox_of(kind, p), |_| false);
        c.crossed_water |= crossed.water;
        if crossed.forgotten {
            c.fall_distance = 0.0;
        }
    }

    /// Fall distance of a minecart after movements that went `dy` up in all, then its landing.
    fn cart_falls(&mut self, c: &mut Cart, dy: f64) {
        c.fall_distance = rc_physics::fall_after(c.fall_distance, dy, c.in_water || c.crossed_water, c.in_lava);
        if !c.on_ground {
            return;
        }
        if c.fall_distance > 0.0 {
            let effect = self.cart_on_pos(c, 0.2);
            self.cart_fall_on(c, effect);
            let st = self.st(c.support.unwrap_or(effect));
            self.game_event_src("minecraft:hit_ground", c.pos, Some(Src::Other), Some(st));
        }
        c.fall_distance = 0.0;
    }

    /// The fall of a boat's movement `m` once the blocks crossed have acted: its vertical speed
    /// kept, its fall forgotten on the ground; no landing effect, never fall damage.
    pub(crate) fn boat_falls(&mut self, c: &mut Cart, m: Move) {
        let dy = Move::rise(&[m]);
        if c.fall_distance != 0.0 || dy < 0.0 {
            self.cart_crossed_by_fall(c, &[m]);
            c.fall_distance = rc_physics::fall_after(c.fall_distance, dy, c.in_water || c.crossed_water, c.in_lava);
        }
        c.boat.float.remember_vertical_speed(c.vel[1]);
        if c.on_ground && !self.cart_is_passenger(c) {
            c.fall_distance = 0.0;
        }
    }

    /// The movement with collisions, without the effects of the blocks passed through (a boat
    /// applies them itself after its move).
    pub(crate) fn cart_move_without_effects(&mut self, c: &mut Cart, mut delta: [f64; 3]) {
        // Stuck in the previous tick: reduced movement, velocity reset to zero.
        if l2(c.stuck) > 1.0e-7 {
            delta = std::array::from_fn(|i| delta[i] * c.stuck[i]);
            c.stuck = [0.0; 3];
            c.vel = [0.0; 3];
        }
        self.cart_move_raw(c, delta);
    }

    /// Piston push: capped at 0.51 block per axis and per tick (the minecart's own total), a stuck
    /// state cleared without slowing the push, collisions, the block effects of its own move,
    /// then those the piston applies after every pushed entity (twice in all, like the game). A
    /// push the cap brings to zero moves nothing but still runs both passes, as in the game.
    pub(crate) fn cart_piston_move(&mut self, c: &mut Cart, d: [f64; 3]) {
        if c.removed {
            return;
        }
        if self.cart_improved(c) {
            self.improved_piston_move(c, d);
            return;
        }
        let from = c.pos;
        self.cart_move_by_piston(c, d);
        for _ in 0..2 {
            self.cart_effects_then_fall(c, c.pos[1] - from[1]);
        }
        if c.kind.is_boat() && !c.removed {
            self.boat_falls(c, Move::straight(from, c.pos));
        }
    }

    /// The movement a piston gives, under its cap.
    pub(super) fn cart_move_by_piston(&mut self, c: &mut Cart, d: [f64; 3]) {
        let d = c.piston_deltas.limit(self.time, d);
        if d != [0.0; 3] {
            if l2(c.stuck) > 1.0e-7 {
                c.stuck = [0.0; 3];
                c.vel = [0.0; 3];
            }
            self.cart_move_raw(c, d);
        }
    }

    fn cart_move_raw(&mut self, c: &mut Cart, delta: [f64; 3]) {
        let start = c.bbox();
        let from = c.pos;
        // An improved minecart passes through the block under its rail and the one a slope leans on.
        let improved = self.cart_improved(c);
        // The movement meets the solid entities and all that one can push, except what rides the
        // cart (a shulker carried in it). A cart at rest looks for nobody.
        let mv = if delta == [0.0; 3] {
            delta
        } else if improved {
            let (world, through) = (self.world_for_room(Self::room_for_vehicle(c)), self.cells_past_track(from));
            collide::resolve(&PastTrack { world, through: &through }, &start, delta, c.on_ground, 0.0)
        } else {
            collide::resolve(&self.world_for_room(Self::room_for_vehicle(c)), &start, delta, c.on_ground, 0.0)
        };
        let ml = l2(mv);
        if ml > 1.0e-7 || l2(delta) - ml < 1.0e-7 {
            for (p, v) in c.pos.iter_mut().zip(mv) {
                *p += v;
            }
            if improved {
                c.improved.moves.record(from, c.pos, delta);
            }
        }
        let xc = !equal(delta[0], mv[0]);
        let zc = !equal(delta[2], mv[2]);
        c.horizontal_collision = xc || zc;
        // No player drives a minecart: the server is always authoritative (ground updated even
        // without vertical movement).
        c.vertical_collision = delta[1] != mv[1];
        let below = c.vertical_collision && delta[1] < 0.0;
        c.on_ground = below;
        c.support = match below {
            true if improved => {
                let through = self.cells_past_track(c.pos);
                rc_physics::support_of(&PastTrack { world: self.world(), through: &through }, &c.bbox(), c.pos)
            }
            true => rc_physics::support_of(&self.world(), &c.bbox(), c.pos),
            false => None,
        };
        let effect = self.cart_on_pos(c, 0.2);
        let effect_st = self.st(effect);
        // Bounce: no bounce of its own; bouncing block
        // under the minecart × 0.8 (non-living entity).
        if (delta[1].abs() > 0.0 && c.vertical_collision) || c.horizontal_collision {
            let cur = c.vel;
            let mut v = cur;
            if xc {
                v[0] = -cur[0] * 0.0;
            }
            if zc {
                v[2] = -cur[2] * 0.0;
            }
            let mut bounced = false;
            if c.vertical_collision {
                // A minecart's gravity drops to 0.005 in water, a boat's stays 0.04.
                let gravity = if c.no_gravity {
                    0.0
                } else if c.in_water && !c.kind.is_boat() {
                    0.005
                } else {
                    0.04
                };
                let mut r = 0.0;
                if below && -cur[1] > gravity && !self.btag_id(effect, crate::tag_bits::TagId::SuppressesBounce) {
                    let b = self.phys.bounce.get(effect_st as usize).copied().unwrap_or(0.0) * 0.8;
                    r = f64::from(b).max(0.0);
                }
                v[1] = if r > 0.0 {
                    bounced = true;
                    let portion = mv[1] / cur[1];
                    let comp = portion * gravity;
                    let drag = 1.0 + (f64::from(0.95f32) - 1.0) * portion;
                    (comp - cur[1]) * drag * r
                } else {
                    -cur[1] * 0.0
                };
            }
            if bounced {
                self.bounced_off(c.pos, c.support, effect_st, true, Src::Other);
                c.track.look_next();
            }
            c.vel = v;
        }
        // Movement emission (`EVENTS`): not on the rail or on the ground, without sound.
        if !self.cart_is_passenger(c) {
            self.cart_movement_events(c, mv, effect, effect_st);
        }
        // Speed factor: 1 on a rail.
        let here = c.block_pos();
        let f = if self.btag_id(here, crate::tag_bits::TagId::Rails) { 1.0 } else { self.cart_speed_factor(c) };
        c.vel[0] *= f64::from(f);
        c.vel[2] *= f64::from(f);
    }

    /// The speed factor of the off-rail block (honey, soul sand): block present, otherwise below.
    fn cart_speed_factor(&self, c: &Cart) -> f32 {
        let s = self.st(c.block_pos());
        let f = self.phys.speed_factor.get(s as usize).copied().unwrap_or(1.0);
        let name = self.state_name(s);
        if name == "minecraft:water" || name == "minecraft:bubble_column" || f != 1.0 {
            return f;
        }
        let b = self.st(self.cart_on_pos(c, 0.500_001));
        self.phys.speed_factor.get(b as usize).copied().unwrap_or(1.0)
    }

    /// Main supporting block, otherwise under the feet.
    pub(crate) fn cart_on_pos(&self, c: &Cart, off: f32) -> [i32; 3] {
        self.on_pos(c.pos, c.support, off)
    }

    /// Step events (emission `EVENTS`).
    fn cart_movement_events(&mut self, c: &mut Cart, mv: [f64; 3], effect: [i32; 3], effect_st: u32) {
        let on = self.cart_on_pos(c, 1.0e-5);
        let on_st = self.st(on);
        let climbing = self.climbable_state(on_st);
        let full = l2(mv).sqrt();
        let h = (mv[0] * mv[0] + mv[2] * mv[2]).sqrt();
        c.move_dist += if climbing { (full * f64::from(0.6f32)) as f32 } else { (h * f64::from(0.6f32)) as f32 };
        if c.move_dist > c.next_step && !self.view().is_air(on_st) {
            let same = on == effect;
            let mut produced = self.cart_step_event(c, effect, effect_st, same);
            if !same {
                produced |= self.cart_step_event(c, on, on_st, true);
            }
            if produced {
                c.next_step = c.move_dist.trunc() + 1.0;
            } else if c.in_water {
                c.next_step = c.move_dist.trunc() + 1.0;
                self.game_event_src("minecraft:swim", c.pos, Some(Src::Other), None);
            }
        }
    }

    fn cart_step_event(&mut self, c: &Cart, _p: [i32; 3], st: u32, vibrate: bool) -> bool {
        if self.view().is_air(st) {
            return false;
        }
        let climb = self.climbable_state(st);
        if !(c.on_ground || climb || c.on_rails) {
            return false;
        }
        if vibrate {
            self.game_event_src("minecraft:step", c.pos, Some(Src::Other), Some(st));
        }
        true
    }

    /// Fall onto a block (reaction of the touched block, then fall damage): distance and factor
    /// according to the block (pointed dripstone tip + 2.5 ×2, bed and shelf fungus ÷ 2, hay and
    /// honey × 0.2, slime × 0, powder snow nothing; farmland draws from the world's random draw,
    /// honey plays its slide), then the TNT minecart explodes from 3 blocks and the
    /// passengers take the fall.
    fn cart_fall_on(&mut self, c: &mut Cart, p: [i32; 3]) {
        let rc_physics::FallRule::Damage(dist, mult, ty) = self.phys.fall_rule(self.st(p), c.fall_distance, false)
        else {
            return;
        };
        match self.bname(p) {
            "minecraft:farmland" => {
                let _ = self.bs.rng.next_float();
            }
            "minecraft:honey_block" => {
                if !c.silent {
                    self.world_sound("minecraft:block.honey_block.slide", 6, c.pos, 1.0, 1.0);
                }
                self.cart_event(c, 54);
            }
            _ => {}
        }
        self.cart_takes_fall(c, dist, mult, ty);
    }

    /// Fall taken by a minecart, its own or its vehicle's.
    pub(crate) fn cart_takes_fall(&mut self, c: &mut Cart, dist: f64, mult: f64, ty: &str) {
        if c.kind == CKind::Tnt && dist >= 3.0 {
            let power = dist / 10.0;
            self.tnt_cart_explode_lit(c, power * power);
        }
        if !c.passengers.is_empty() {
            self.propagate_fall_to(&c.passengers.clone(), dist, mult, ty);
        }
    }

    /// Effects of the blocks at the position (after each movement and once in the tick):
    /// block stepped on the ground (slime, redstone ore, sculk), then blocks touched in x, y, z
    /// order (plates, tripwire, big dripleaf, detector rail, cobweb and powder snow that entangle, cactus, the slide
    /// down a honey block's side), then the deferred effects in the game's order: freezing, fire
    /// (ignition then damage of each fire), lava and lava cauldrons, water, its cauldrons and powder snow
    /// that extinguish; finally the fire state (rain, extinguishing sound, −1 off fire). A cart is
    /// not living: it never breaks turtle eggs. A bubble column pushes it like any entity the
    /// server moves.
    pub(crate) fn cart_block_effects(&mut self, c: &mut Cart) {
        self.cart_block_effects_along(c, &[]);
    }

    /// The same for the blocks crossed on `path` (improved minecarts), each once, in the order of the
    /// way, the deferred effects step by step; a portal on the way takes the cart. An empty path: the
    /// blocks of the box where it stands.
    pub(super) fn cart_block_effects_along(&mut self, c: &mut Cart, path: &[Move]) {
        if c.removed {
            return;
        }
        if c.on_ground {
            let p = self.cart_on_pos(c, 0.2);
            let s = self.st(p);
            self.cart_step_on(c, (p, s));
        }
        let was_on_fire = c.fire > 0;
        let before = c.fire;
        let cells = crossed_cells(c, path);
        let (mut steps, mut last) = (smallvec::SmallVec::<[StepEffects; 1]>::new(), 0);
        let mut now = StepEffects::default();
        self.carts.ticking = Some((c.pos, c.kind));
        let mut entered: PerCell<[i32; 3]> = PerCell::new();
        for (p, from, to, step) in cells {
            // Destroyed on the way (cactus): it touches nothing more.
            if c.removed {
                break;
            }
            let state = self.st(p);
            if self.data.states.get(state as usize).is_some_and(|i| i.has(rc_data::flags::AIR)) {
                continue;
            }
            let name = self.bname(p);
            // On a way, a cell acts for the first segment that touches it. A tripwire and an End portal
            // are only touched by their shape: each segment is tried (a second time changes nothing).
            if !path.is_empty() && !matches!(name, "minecraft:tripwire" | "minecraft:end_portal") {
                if entered.contains(&p) {
                    continue;
                }
                entered.push(p);
            }
            if step != last {
                last = step;
                steps.push(std::mem::take(&mut now));
            }
            match name {
                n if n.ends_with("pressure_plate") => self.plate_entity_inside(p, crate::mobs::recent::vibration::Src::Other),
                "minecraft:tripwire" => {
                    let (width, height) = c.kind.size();
                    let straight = (0..3).filter(|&i| from[i] != to[i]).count() > 1;
                    self.tripwire_entity_inside(p, false, from, to, width / 2.0, height, straight);
                }
                "minecraft:big_dripleaf" => self.dripleaf_entity_inside(p, c.on_ground, c.pos[1]),
                "minecraft:bubble_column" if c.kind.is_boat() => self.boat_in_bubble_column(c, p),
                "minecraft:detector_rail" => self.detector_rail_inside(p),
                "minecraft:cobweb" => {
                    c.fall_distance = 0.0;
                    c.stuck = [0.25, f64::from(0.05f32), 0.25];
                }
                "minecraft:powder_snow" => {
                    c.fall_distance = 0.0;
                    c.stuck = [f64::from(0.9f32), 1.5, f64::from(0.9f32)];
                    // Snowflakes when it moves (world's random draw).
                    if (c.vel[0] != 0.0 || c.vel[2] != 0.0) && self.bs.rng.next_int_bound(2) != 0 {
                        let k = 0.083_333_336f32;
                        let sx = (self.bs.rng.next_float() * 2.0 - 1.0) * k;
                        let sz = (self.bs.rng.next_float() * 2.0 - 1.0) * k;
                        let at = [c.pos[0], f64::from(p[1] + 1), c.pos[2]];
                        self.particles_full("minecraft:snowflake", 0, at, [0.0; 3], [sx, 0.05, sz], 1, 1);
                    }
                    now.quench.push((p, true));
                    now.freeze = true;
                }
                "minecraft:cactus" => {
                    self.cart_hurt(c, "minecraft:cactus", 1.0, None);
                }
                "minecraft:honey_block" => self.cart_slides_down_honey(c, p),
                // Crossed by a short segment that ends out of it: no push, like the game.
                "minecraft:bubble_column" if !path.is_empty() && !column_reached(c, from, to, p) => {}
                "minecraft:bubble_column" => {
                    let drag_down = self.view().get_bool(self.st(p), rc_data::PropKey::Drag);
                    self.cart_bubble_column(c, p, drag_down);
                }
                "minecraft:fire" => now.fires.push(1.0),
                "minecraft:soul_fire" => now.fires.push(2.0),
                "minecraft:lava_cauldron" => now.lava += 1,
                "minecraft:water_cauldron" | "minecraft:powder_snow_cauldron" => now.quench.push((p, false)),
                // Where it stands, `carts_portal_tick` looks.
                "minecraft:nether_portal" | "minecraft:end_portal" | "minecraft:end_gateway" if !path.is_empty() => {
                    self.vehicle_portal_mark(c.id, p, from, to, c.kind.size());
                }
                _ => {}
            }
            match self.fluid_met(c, p, from, to) {
                1 => now.water = true,
                2 => now.lava += 1,
                _ => {}
            }
        }
        steps.push(now);
        self.carts.ticking = None;
        // Freezing can only stop through fire or lava: read only in that case.
        let thaws = steps.iter().any(|s| !s.fires.is_empty() || s.lava > 0);
        let was_freezing = thaws && crate::nbtio::int(&c.nbt, "TicksFrozen").unwrap_or(0) > 0;
        for s in &steps {
            self.cart_inside_effects(c, s);
        }
        // Its fall, once the blocks crossed have acted.
        if !c.removed && !c.kind.is_boat() {
            let here = [Move::straight(c.pos, c.pos)];
            let moves = if path.is_empty() { &here } else { path };
            let dy = Move::rise(moves);
            if c.fall_distance != 0.0 || dy < 0.0 {
                self.cart_crossed_by_fall(c, moves);
                self.cart_falls(c, dy);
            }
        }
        // End of effects: rain, extinguishing sound, 0 off fire (only the player keeps −20).
        if !c.removed {
            let top = [c.pos[0].floor() as i32, c.bbox().max[1].floor() as i32, c.pos[2].floor() as i32];
            // Rain only extinguishes a burning minecart (otherwise nothing changes): tests skipped.
            if c.fire > 0 && (self.is_raining_at(c.block_pos()) || self.is_raining_at(top)) {
                c.fire = c.fire.min(0);
            }
            let freezing = thaws && crate::nbtio::int(&c.nbt, "TicksFrozen").unwrap_or(0) > 0;
            if (was_on_fire && c.fire <= 0) || (was_freezing && !freezing) {
                if self.may_hiss(c.id, c.silent) {
                    let pitch = 1.6 + (c.rng.next_float() - c.rng.next_float()) * 0.4;
                    self.world_sound("minecraft:entity.generic.extinguish_fire", 6, c.pos, 0.7, pitch);
                }
            }
            if c.fire <= 0 && c.fire <= before {
                c.fire = 0;
            }
        }
    }

    /// The fluid of block `p` (1 water, 2 lava) that the box of `c` meets from `from` to `to`, up to its
    /// surface; 0 without any.
    fn fluid_met(&self, c: &Cart, p: [i32; 3], from: [f64; 3], to: [f64; 3]) -> u8 {
        let kind = self.fluid_at(p).kind;
        if kind == 0 {
            return 0;
        }
        let o = p.map(f64::from);
        let fluid = rc_physics::Aabb { min: o, max: [o[0] + 1.0, o[1] + self.fluid_height_at(p), o[2] + 1.0] };
        let travel = std::array::from_fn(|i| to[i] - from[i]);
        let met = crate::mobs::nether::ghast::collided_along(&super::bbox_of(c.kind, from), travel, &[fluid]);
        if met { kind } else { 0 }
    }

    /// Honey block at `p` touched by the minecart: falling along its side, the cart takes the
    /// honey's speed, forgets its fall and makes the slide effects (world draws, neutral sound,
    /// event 53), like any vehicle in the game.
    fn cart_slides_down_honey(&mut self, c: &mut Cart, p: [i32; 3]) {
        let Some(v) = rc_physics::honey_slide(c.pos, c.vel, c.on_ground, c.width() as f32, p) else {
            return;
        };
        c.vel = v;
        c.fall_distance = 0.0;
        self.object_honey_slide_effects(c.id, c.pos, c.silent);
    }

    /// Deferred effects of the blocks touched in a step, in the game's order (stop as soon as the minecart
    /// is removed): freezing, ignition then damage of each fire, lava (ignition then damage of each
    /// cell), cauldrons and powder snow emptied if the minecart burns, extinguishing.
    fn cart_inside_effects(&mut self, c: &mut Cart, step: &StepEffects) {
        let StepEffects { freeze, fires, lava, water, quench } = step;
        if c.removed {
            return;
        }
        if *freeze {
            let t = crate::nbtio::int(&c.nbt, "TicksFrozen").unwrap_or(0) as i32;
            self.cart_set_frozen(c, (t + 1).min(140));
        }
        if !fires.is_empty() {
            // Always "thaw" with fire; a negative fire goes up by one, ignition 8 s from 0.
            self.cart_set_frozen(c, 0);
            if c.fire < 0 {
                c.fire += 1;
            }
            if c.fire >= 0 && c.fire < 160 {
                c.fire = 160;
            }
            for &d in fires {
                if c.removed {
                    return;
                }
                self.cart_hurt(c, "minecraft:in_fire", d, None);
            }
        }
        if *lava > 0 {
            if c.removed {
                return;
            }
            self.cart_set_frozen(c, 0);
            if c.fire < 300 {
                c.fire = 300;
            }
            for _ in 0..*lava {
                if c.removed {
                    return;
                }
                self.cart_lava_hurt(c);
            }
        }
        if *water || !quench.is_empty() {
            for &(p, snow) in quench {
                if c.removed {
                    return;
                }
                if c.fire > 0 {
                    if snow {
                        if self.rule("minecraft:mob_griefing", true) {
                            self.destroy_block(p, false, 512);
                        }
                    } else {
                        let s = self.st(p);
                        let s = if self.bname(p) == "minecraft:powder_snow_cauldron" {
                            let w = self.default_state("minecraft:water_cauldron");
                            self.view().set_int(w, PropKey::Level, self.view().get_int(s, PropKey::Level))
                        } else {
                            s
                        };
                        self.cauldron_lower(p, s);
                    }
                }
            }
            if !c.removed {
                c.fire = c.fire.min(0);
            }
        }
    }

    /// Lava damage (4) and burning sound if the hit lands.
    pub(crate) fn cart_lava_hurt(&mut self, c: &mut Cart) {
        // An already removed minecart "takes" the hit (sound included), as in the game.
        let hit = self.cart_hurt(c, "minecraft:lava", 4.0, None);
        if hit && !c.silent {
            let pitch = 2.0 + c.rng.next_float() * 0.4;
            self.world_sound("minecraft:entity.generic.burn", 6, c.pos, 0.4, pitch);
        }
    }

    /// Set on fire for `ticks`, a longer fire kept; the ignition thaws it.
    pub(crate) fn cart_ignite(&mut self, c: &mut Cart, ticks: i32) {
        c.fire = c.fire.max(ticks);
        self.cart_set_frozen(c, 0);
    }

    /// Freezing ticks (kept field and synchronized data 7).
    pub(super) fn cart_set_frozen(&mut self, c: &mut Cart, t: i32) {
        let old = crate::nbtio::int(&c.nbt, "TicksFrozen").unwrap_or(0) as i32;
        if old == t {
            return;
        }
        if t == 0 {
            crate::nbtio::remove(&mut c.nbt, "TicksFrozen");
        } else {
            crate::nbtio::set(&mut c.nbt, "TicksFrozen", rc_proto::nbt::Nbt::Int(t));
        }
        c.set_meta(7, rc_packets::entity::Meta::Int(t));
    }

    /// Fluids: water (splash, current), lava. Water puts a fire out with the other blocks
    /// touched (`cart_block_effects`).
    pub(crate) fn cart_fluids(&mut self, c: &mut Cart) {
        let eye = c.pos[1] + c.kind.eye_height();
        let mut flow = c.vel;
        let w = self.world();
        let (water, lava, _) =
            rc_physics::scan_fluids_entity(&w, &self.phys, &c.bbox(), c.pos, eye, true, self.fast_lava(), &mut flow);
        c.vel = flow;
        let in_water = water > 0.0;
        if in_water && !c.in_water && !c.first_tick {
            self.cart_splash(c);
        }
        (c.in_water, c.crossed_water) = (in_water, false);
        c.in_lava = !c.first_tick && lava > 0.0;
    }

    /// The splash in the water of a non-living entity (volume × 0.2); the server
    /// particles are not sent, the random draw is consumed like the game. A boat a player pilots
    /// splashes with its pilot's motion × 0.9: a passenger's motion is always zero on the server.
    fn cart_splash(&mut self, c: &mut Cart) {
        let player_pilots = crate::boat::riding::player_pilots(c);
        let (v, factor) = if player_pilots { ([0.0; 3], 0.9f32) } else { (c.vel, 0.2f32) };
        let speed = sound_speed(v, factor);
        let splash = Splash { category: 6, pos: c.pos, speed, width: c.width() as f32, silent: c.silent };
        self.thing_splash(splash, &mut c.rng, Some(Src::Other));
    }

    /// A simple minecart that rolls takes aboard, while empty, the first thing touched that rides
    /// nothing: a mob (except iron golems), a mannequin, a boat; it pushes the players, the golems and
    /// the rest. Otherwise it only pushes minecarts.
    fn cart_push_and_pickup(&mut self, c: &mut Cart) {
        let b = c.bbox();
        let hit = rc_physics::Aabb {
            min: [b.min[0] - f64::from(0.2f32), b.min[1], b.min[2] - f64::from(0.2f32)],
            max: [b.max[0] + f64::from(0.2f32), b.max[1], b.max[2] + f64::from(0.2f32)],
        };
        let rolling = c.kind == CKind::Rideable && c.vel[0] * c.vel[0] + c.vel[2] * c.vel[2] >= 0.01;
        if rolling {
            let touched = self.cart_touched_mobs(c, &hit);
            for &id in &touched {
                let Some(i) = self.mob_index(id) else { continue };
                let Some(mut m) = self.mobs.list.take(i) else { continue };
                let golem = m.kind == crate::mobs::species::Kind::IronGolem;
                if !golem && !c.is_vehicle() && m.mount.vehicle.is_none() {
                    self.cart_mob_start_riding(c, &mut m);
                } else {
                    self.cart_push_mob(c, &mut m);
                }
                self.mobs.list.put(i, m);
            }
            self.carts.touched = touched;
            self.cart_pushed_back_by_players(c, &hit);
            self.vehicle_meets_mannequins(c, &hit, true);
        }
        // Other vehicles touched, rolling or not.
        self.cart_meets_vehicles(c, &hit, rolling, true);
    }

    /// Pushable mobs `c` touches in `hit`, those of the same stack aside, in list order. The list is the
    /// buffer kept from one tick to the next (`Carts::touched`): the caller puts it back there.
    pub(super) fn cart_touched_mobs(&mut self, c: &Cart, hit: &rc_physics::Aabb) -> Vec<i32> {
        let mut touched = std::mem::take(&mut self.carts.touched);
        touched.clear();
        let root = self.root_of_entity(c.id);
        touched.extend(
            self.mobs
                .list
                .iter()
                .filter(|m| m.alive() && m.touches(hit) && self.root_of(m.id, m.mount.vehicle) != root)
                .filter(|m| self.mob_pushable(m) && self.teams_allow_push(Some(c.uuid), Some(m.uuid)))
                .map(|m| m.id),
        );
        touched
    }

    /// The players `c` touches in `hit` push it back (never boarded); true if there are some.
    pub(super) fn cart_pushed_back_by_players(&self, c: &mut Cart, hit: &rc_physics::Aabb) -> bool {
        let mut some = false;
        let root = self.root_of_entity(c.id);
        for p in self.pushable_players() {
            let touched = p.root != root && !p.asleep && p.bbox.intersects(hit);
            if touched && self.teams_allow_pushing_player(Some(c.uuid), p.name) {
                Self::cart_pushed_back_by_player(c, p.pos);
                some = true;
            }
        }
        some
    }

    /// The other vehicles `c` touches in `hit`. One that deals with everything (`all`: simple, and
    /// rolling in the former behaviour) meets those its team lets it push, boats included: one that
    /// rides nothing gets on while `c` is empty, if this is when it takes who it touches (`boards`).
    /// Any other one only pushes the minecarts it does not carry. True if it pushed some.
    pub(super) fn cart_meets_vehicles(
        &mut self,
        c: &mut Cart,
        hit: &rc_physics::Aabb,
        all: bool,
        boards: bool,
    ) -> bool {
        let mut some = false;
        let improved = self.minecart_improvements;
        for i in 0..self.carts.list.len() {
            let Some(o) = self.carts.list[i].as_deref().filter(|o| !o.removed && o.bbox().intersects(hit)) else {
                continue;
            };
            let (id, boat) = (o.id, o.kind.is_boat());
            let met = if all { self.teams_allow_push(Some(c.uuid), Some(o.uuid)) } else { !boat && !c.carries(id) };
            if !met {
                continue;
            }
            if boat && !c.is_vehicle() && !self.rides.carried(id) {
                if boards {
                    self.other_boards_cart(c, id);
                }
                continue;
            }
            // A boat pushes nothing of its own stack.
            let apart = if boat { self.root_of_entity(id) != self.root_of_entity(c.id) } else { !o.carries(c.id) };
            if apart && let Some(o) = self.carts.list[i].as_mut() {
                Self::cart_push_vehicle(c, o, improved);
            }
            some = true;
        }
        some
    }

    /// Minecart `c` touching vehicle `o`: another minecart is pushed by the minecart rule, a boat
    /// pushes back by its own rule.
    fn cart_push_vehicle(c: &mut Cart, o: &mut Cart, improved: bool) {
        if o.kind.is_boat() {
            crate::boat::physics::boat_push_vehicle(o, c);
        } else if let Some((xa, za)) = Self::cart_push_amount(o.pos, c.pos) {
            Self::push_other_minecart(o, c, xa, za, improved);
        }
    }

    /// Push between minecarts: normalized difference, × min(1, 1/d) × 0.1 × 0.5;
    /// `None` if the two coincide.
    pub(crate) fn cart_push_amount(me: [f64; 3], other: [f64; 3]) -> Option<(f64, f64)> {
        let xa = other[0] - me[0];
        let za = other[2] - me[2];
        let dd = xa * xa + za * za;
        if dd < f64::from(1.0e-4f32) {
            return None;
        }
        let dd = dd.sqrt();
        let pow = (1.0 / dd).min(1.0);
        let k = pow * f64::from(0.1f32) * 0.5;
        Some((xa / dd * k, za / dd * k))
    }

    /// `cart.push(e)` against an entity that is not a minecart: the minecart moves aside, the other
    /// receives the quarter (given back to the caller).
    pub(crate) fn cart_pushed_by(c: &mut Cart, other: [f64; 3]) -> Option<(f64, f64)> {
        let (xa, za) = Self::cart_push_amount(c.pos, other)?;
        Self::cart_push_vel(c, -xa, -za);
        Some((xa / 4.0, za / 4.0))
    }

    /// The push `me` gets from another minecart (old behavior: only if the other is in the axis).
    fn push_other_minecart(me: &mut Cart, other: &mut Cart, xa: f64, za: f64, improved: bool) {
        use crate::mobs::mth::normalize;
        let o = normalize([other.pos[0] - me.pos[0], 0.0, other.pos[2] - me.pos[2]]);
        let dir = [o[0], o[2]];
        let r = me.yaw * crate::mobs::mth::DEG;
        let f = normalize([f64::from(crate::mobs::mth::cos(r)), 0.0, f64::from(crate::mobs::mth::sin(r))]);
        let facing = [f[0], f[2]];
        let dot = (dir[0] * facing[0] + dir[1] * facing[1]).abs();
        if dot < f64::from(0.8f32) && !improved {
            return;
        }
        let m = me.vel;
        let e = other.vel;
        let me_f = me.kind == CKind::Furnace;
        let other_f = other.kind == CKind::Furnace;
        if other_f && !me_f {
            me.vel = [m[0] * 0.2, m[1], m[2] * 0.2];
            Self::cart_push_vel(me, e[0] - xa, e[2] - za);
            other.vel = [e[0] * 0.95, e[1], e[2] * 0.95];
        } else if !other_f && me_f {
            other.vel = [e[0] * 0.2, e[1], e[2] * 0.2];
            Self::cart_push_vel(other, m[0] + xa, m[2] + za);
            me.vel = [m[0] * 0.95, m[1], m[2] * 0.95];
        } else {
            let xdd = (e[0] + m[0]) / 2.0;
            let zdd = (e[2] + m[2]) / 2.0;
            me.vel = [m[0] * 0.2, m[1], m[2] * 0.2];
            Self::cart_push_vel(me, xdd - xa, zdd - za);
            other.vel = [e[0] * 0.2, e[1], e[2] * 0.2];
            Self::cart_push_vel(other, xdd + xa, zdd + za);
        }
    }

    /// The addition of velocity to an entity (added velocity, immediate send requested).
    fn cart_push_vel(c: &mut Cart, x: f64, z: f64) {
        c.vel[0] += x;
        c.vel[2] += z;
        c.needs_sync = true;
    }

    /// General rule of the push between entities (`this` at `from`, the other at `to`): difference along the
    /// largest axis, × min(1, 1/√d) × 0.05; `None` under 0.01.
    pub(crate) fn entity_push_amount(from: [f64; 3], to: [f64; 3]) -> Option<(f64, f64)> {
        let (xa, za) = (to[0] - from[0], to[2] - from[2]);
        let dd = xa.abs().max(za.abs());
        if dd < f64::from(0.01f32) {
            return None;
        }
        let dd = dd.sqrt();
        let pow = (1.0 / dd).min(1.0);
        // The game's order of operations: normalised, then × pow, then × 0.05 (bit for bit).
        let scale = |v: f64| v / dd * pow * f64::from(0.05f32);
        Some((scale(xa), scale(za)))
    }

    /// `mob.push(cart)` (general rule): the mob recoils, the minecart advances if it is empty.
    pub(super) fn cart_push_mob(&mut self, c: &mut Cart, m: &mut crate::mobs::mob::Mob) {
        let Some((xa, za)) = Self::entity_push_amount(m.pos(), c.pos) else { return };
        if m.mount.passengers.is_empty() && self.mob_pushable(m) {
            m.vel[0] -= xa;
            m.vel[2] -= za;
            m.needs_sync = true;
        }
        if !c.is_vehicle() {
            Self::cart_push_vel(c, xa, za);
        }
    }

    /// `player.push(cart)` (general rule) by a player at `player`. The player's share is only
    /// applied to their velocity on the server side, which the game does not send back to this
    /// player (neither "velocity modified" flag nor packet): with no observable effect, it is not
    /// reproduced.
    fn cart_pushed_back_by_player(c: &mut Cart, player: [f64; 3]) {
        let Some((xa, za)) = Self::entity_push_amount(player, c.pos) else { return };
        if !c.is_vehicle() {
            Self::cart_push_vel(c, xa, za);
        }
    }

    /// The player pushes the minecarts they touch (entity push → `cart.push(player)`): the
    /// minecart moves aside (the player's share, server side only, has no observable effect).
    pub(crate) fn player_pushes_carts(&mut self) {
        if self.game_mode == 3 || self.life.vit.dead {
            return;
        }
        let pb = self.player_aabb();
        let ppos = self.pos;
        // Never the vehicle under it, even through the mob it rides.
        let root = self.root_of(self.player_id, self.player_seat_or_vehicle());
        for i in 0..self.carts.list.len() {
            let touched = self.carts.list[i].as_ref().is_some_and(|c| {
                let under = c.id == root || (c.kind.is_boat() && self.root_of_entity(c.id) == root);
                !c.removed && !under && c.bbox().intersects(&pb) && self.teams_allow_push(None, Some(c.uuid))
            });
            let Some(c) = self.carts.list[i].as_mut().filter(|_| touched) else { continue };
            if c.kind.is_boat() {
                // The boat's own push rule: only a player whose feet are not above its bottom.
                if ppos[1] <= c.pos[1] {
                    crate::boat::physics::boat_moves_aside(c, ppos);
                }
            } else {
                Self::cart_pushed_by(c, ppos);
            }
        }
    }

    /// Is the minecart itself a passenger?
    fn cart_is_passenger(&self, c: &Cart) -> bool {
        self.rides.carried(c.id)
    }

    /// Movement intention of the player: left/right and
    /// forward/back keys rotated according to their yaw.
    pub(crate) fn player_move_intent(&self) -> [f64; 3] {
        let k = self.mobs.mounts.riding.keys;
        let (fwd, back, left, right) = (k & 1 != 0, k & 2 != 0, k & 4 != 0, k & 8 != 0);
        let l = if left == right { 0.0f32 } else if left { 1.0 } else { -1.0 };
        let f = if fwd == back { 0.0f32 } else if fwd { 1.0 } else { -1.0 };
        let input = [f64::from(l), 0.0, f64::from(f)];
        let len = l2(input);
        if len < 1.0e-7 {
            return [0.0; 3];
        }
        let v = if len > 1.0 { input.map(|x| x / len.sqrt()) } else { input };
        let r = self.yaw * crate::mobs::mth::DEG;
        let (s, co) = (f64::from(crate::mobs::mth::sin(r)), f64::from(crate::mobs::mth::cos(r)));
        [v[0] * co - v[2] * s, v[1], v[2] * co + v[0] * s]
    }
}
