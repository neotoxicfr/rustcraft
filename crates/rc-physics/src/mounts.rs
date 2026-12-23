//! Physics of the vehicles piloted by the local player (`docs/specs/mounts.md` § 3): boats and
//! rafts, equines, camels, pig and strider, happy ghast, nautilus.
//!
//! The tick receives the pilot's input set at the previous tick ([`Pilot`]); the application copies
//! the entity's position and rotations before the tick and hands them back afterwards.

use crate::body::{Move, each_crossed_block};
use crate::{
    Aabb, BUBBLES_DOWN, DEG, Fluid, Input, Tables, World, below_of, collide, cos_t, inside, is_free, l2, sin_t, sub, support_of,
};

mod boat_float;
pub use boat_float::{BoatBody, BoatFloat};

/// Kind of simulated vehicle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Boat or raft (with or without chest).
    Boat,
    /// Horse, donkey, mule, skeleton and zombie horses. `float`: floats when ridden (tag
    /// `can_float_while_ridden`, all except the skeleton horse); `water_slowdown` 0.8 (skeleton 0.96).
    Equine {
        float: bool,
        water_slowdown: f32,
    },
    /// Camel, camel husk.
    Camel,
    Pig,
    Strider,
    HappyGhast,
    Nautilus,
}

/// Boat state (§ 3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    InWater,
    UnderWater,
    UnderFlowingWater,
    OnLand,
    #[default]
    InAir,
}

/// Pilot inputs set at the previous tick: raw keys and sideways / forward inputs
/// (±0.98, "square" correction included).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Controls {
    pub left: bool,
    pub right: bool,
    pub forward: bool,
    pub backward: bool,
    pub jump: bool,
    pub xxa: f32,
    pub zza: f32,
}

impl Controls {
    /// Inputs of a passenger (`movement.md` § 2.4: ×0.98 then "square" correction, without
    /// sneak slowdown or item-use slowdown).
    pub fn from_input(i: Input) -> Self {
        let fwd = f32::from(i8::from(i.forward) - i8::from(i.backward));
        let side = f32::from(i8::from(i.left) - i8::from(i.right));
        let len = (fwd * fwd + side * side).sqrt();
        let (mut sx, mut fz) = if len > 0.0 { (side / len, fwd / len) } else { (0.0, 0.0) };
        if sx != 0.0 || fz != 0.0 {
            sx *= 0.98;
            fz *= 0.98;
            let l = (sx * sx + fz * fz).sqrt();
            let (ax, az) = (sx.abs(), fz.abs());
            let ratio = ax.min(az) / ax.max(az);
            let nl = (l * (1.0 + ratio * ratio).sqrt()).min(1.0);
            sx = sx / l * nl;
            fz = fz / l * nl;
        }
        Controls {
            left: i.left,
            right: i.right,
            forward: i.forward,
            backward: i.backward,
            jump: i.jump,
            xxa: sx,
            zza: fz,
        }
    }
}

/// The piloting player: current rotation, previous tick's inputs, sprint.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pilot {
    pub yaw: f32,
    pub pitch: f32,
    pub controls: Controls,
    pub sprinting: bool,
}

/// Attributes of the mount (received from the server; mob defaults).
#[derive(Debug, Clone, Copy)]
pub struct Attrs {
    pub movement_speed: f64,
    pub jump_strength: f64,
    pub step_height: f64,
    pub flying_speed: f64,
    pub gravity: f64,
    pub friction_modifier: f64,
    pub air_drag_modifier: f64,
    pub movement_efficiency: f64,
    pub water_movement_efficiency: f64,
    pub bounciness: f64,
    pub safe_fall_distance: f64,
    pub fall_damage_multiplier: f64,
}

impl Default for Attrs {
    fn default() -> Self {
        Attrs {
            movement_speed: 0.7,
            jump_strength: 0.42,
            step_height: 0.6,
            flying_speed: 0.4,
            gravity: 0.08,
            friction_modifier: 1.0,
            air_drag_modifier: 1.0,
            movement_efficiency: 0.0,
            water_movement_efficiency: 0.0,
            bounciness: 0.0,
            safe_fall_distance: 3.0,
            fall_damage_multiplier: 1.0,
        }
    }
}

impl Attrs {
    /// Replaces the attribute `name` (`minecraft:…`) if it is used by the mount physics.
    pub fn set(&mut self, name: &str, v: f64) {
        let slot = match name.strip_prefix("minecraft:").unwrap_or(name) {
            "movement_speed" => &mut self.movement_speed,
            "jump_strength" => &mut self.jump_strength,
            "step_height" => &mut self.step_height,
            "flying_speed" => &mut self.flying_speed,
            "gravity" => &mut self.gravity,
            "friction_modifier" => &mut self.friction_modifier,
            "air_drag_modifier" => &mut self.air_drag_modifier,
            "movement_efficiency" => &mut self.movement_efficiency,
            "water_movement_efficiency" => &mut self.water_movement_efficiency,
            "bounciness" => &mut self.bounciness,
            "safe_fall_distance" => &mut self.safe_fall_distance,
            "fall_damage_multiplier" => &mut self.fall_damage_multiplier,
            _ => return,
        };
        *slot = v;
    }
}

/// What the tick asks of the application.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Out {
    /// Boat: paddle state to send (`paddle_boat`).
    pub paddles: Option<(bool, bool)>,
    /// Sitting camel: it stands up (sound, standing posture, change date).
    pub stand_up: bool,
    /// On the ground after the tick: the block 0.2 under it, whose step effect the game runs
    /// for a locally piloted vehicle too (a redstone ore lights up).
    pub stepped_on: Option<[i32; 3]>,
}

/// Locally simulated vehicle.
#[derive(Debug, Clone)]
pub struct Mount {
    pub kind: Kind,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub width: f64,
    pub height: f64,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
    pub fall_distance: f64,
    /// Landed after a fall: the block 0.2 under it and the distance, until the application takes
    /// it (never a boat, nor a happy ghast, which does not fall).
    pub landed_on: Option<([i32; 3], f64)>,
    pub attrs: Attrs,
    pub water_height: f64,
    pub lava_height: f64,
    /// Fast-lava dimension.
    pub fast_lava: bool,
    support: Option<[i32; 3]>,
    /// Its place at the start of the tick, its movements since the last crossed-block pass, and
    /// that pass's buffer.
    old: [f64; 3],
    moves: Vec<Move>,
    seen: Vec<[i32; 3]>,
    /// Scale of its next movement after a cobweb, a berry bush or powder snow (zero: free).
    stuck: [f64; 3],
    // --- Boat ---
    /// Water status, flotation and rotation per tick (shared with the server's boats).
    pub boat: BoatFloat,
    pub paddles: (bool, bool),
    // --- Equines, camel, nautilus ---
    /// Pending jump (or dash), set on receipt of the strength (0: none).
    pub pending_jump: f32,
    /// Rearing slide allowed.
    pub allow_slide: bool,
    /// Rearing (flag 0x20 received from the server).
    pub standing: bool,
    /// Camel sitting or in posture transition ("refuses to move"); sitting outside a transition.
    pub refuse_move: bool,
    pub sitting_still: bool,
    pub dash_cooldown: i32,
    pub dashing: bool,
    // --- Pig, strider ---
    /// Acceleration in progress: (ticks elapsed, duration received).
    pub boost: Option<(i32, i32)>,
    pub suffocating: bool,
    /// The mount's own movement effects (jump boost, slow falling, levitation), as the server
    /// sent them to its rider.
    pub effects: crate::MoveEffects,
}

/// Modified friction factor (`movement.md` § 4.3).
fn corrected(x: f32, m: f64) -> f32 {
    (1.0 - (1.0 - x) * m as f32).clamp(0.0, 1.0)
}

/// Look direction (yaw, pitch in degrees), tabulated sines.
pub fn view_vector(yaw: f32, pitch: f32) -> [f64; 3] {
    let f = pitch * DEG;
    let g = -yaw * DEG;
    let (h, i, j, k) = (cos_t(g), sin_t(g), cos_t(f), sin_t(f));
    [f64::from(i * j), f64::from(-k), f64::from(h * j)]
}

/// Brings an angle back into [−180, 180).
fn wrap(a: f32) -> f32 {
    let r = (a + 180.0).rem_euclid(360.0) - 180.0;
    if r >= 180.0 { r - 360.0 } else { r }
}

/// Pending jump for a received strength `n` (0..100).
pub fn pending_scale(n: i32) -> f32 {
    if n >= 90 { 1.0 } else { 0.4 + 0.4 * n as f32 / 90.0 }
}

impl Mount {
    pub fn new(kind: Kind, pos: [f64; 3], yaw: f32, pitch: f32, width: f64, height: f64) -> Self {
        Mount {
            kind,
            pos,
            vel: [0.0; 3],
            yaw,
            pitch,
            width,
            height,
            on_ground: false,
            horizontal_collision: false,
            vertical_collision: false,
            fall_distance: 0.0,
            landed_on: None,
            attrs: Attrs::default(),
            water_height: 0.0,
            lava_height: 0.0,
            fast_lava: false,
            support: None,
            old: pos,
            moves: Vec::new(),
            seen: Vec::new(),
            stuck: [0.0; 3],
            boat: BoatFloat::default(),
            paddles: (false, false),
            pending_jump: 0.0,
            allow_slide: false,
            standing: false,
            refuse_move: false,
            sitting_still: false,
            dash_cooldown: 0,
            dashing: false,
            boost: None,
            suffocating: false,
            effects: crate::MoveEffects::default(),
        }
    }

    /// A fall of `dist` blocks (factor `mult`) reaches its rider: an equine passes it on only when
    /// it is hurt itself, any other mount always.
    pub fn passes_fall(&self, dist: f64, mult: f64) -> bool {
        let equine = matches!(self.kind, Kind::Equine { .. } | Kind::Camel);
        let (safe, multiplier) = (self.attrs.safe_fall_distance, self.attrs.fall_damage_multiplier);
        !equine || crate::fall_damage(dist, mult, safe, multiplier) > 0.0
    }

    pub fn bounding_box(&self) -> Aabb {
        let r = self.width / 2.0;
        Aabb {
            min: [self.pos[0] - r, self.pos[1], self.pos[2] - r],
            max: [self.pos[0] + r, self.pos[1] + self.height, self.pos[2] + r],
        }
    }

    fn block_pos(&self) -> [i32; 3] {
        self.pos.map(|v| v.floor() as i32)
    }

    fn below(&self, t: &Tables, w: &dyn World, h: f32) -> [i32; 3] {
        below_of(self.support, self.pos, t, w, h)
    }

    fn state(w: &dyn World, p: [i32; 3]) -> u32 {
        w.state(p[0], p[1], p[2]).unwrap_or(0)
    }

    fn is_living(&self) -> bool {
        self.kind != Kind::Boat
    }

    /// Jumps ("jumping" mount): can the controlled mount jump right now?
    pub fn jumpable(&self) -> bool {
        match self.kind {
            Kind::Equine { .. } | Kind::Nautilus => true,
            Kind::Camel => !self.refuse_move,
            _ => false,
        }
    }

    /// The mount's own delay before a new jump (camel and nautilus dash).
    pub fn jump_cooldown(&self) -> i32 {
        match self.kind {
            Kind::Camel | Kind::Nautilus => self.dash_cooldown,
            _ => 0,
        }
    }

    /// Jump strength received from the pilot (§ 3.3, 3.4, 3.7), the mount being saddled.
    pub fn on_jump(&mut self, mut n: i32) {
        match self.kind {
            Kind::Equine { .. } => {}
            Kind::Camel if self.dash_cooldown <= 0 && self.on_ground => {}
            Kind::Nautilus if self.dash_cooldown <= 0 => {
                self.pending_jump = pending_scale(n);
                return;
            }
            _ => return,
        }
        if n < 0 {
            n = 0;
        } else {
            self.allow_slide = true;
        }
        self.pending_jump = pending_scale(n);
    }

    /// Acceleration decided by the server (received metadata): duration `total` in ticks.
    pub fn start_boost(&mut self, total: i32) {
        self.boost = Some((0, total));
    }

    /// One tick of the vehicle under local authority.
    pub fn tick(&mut self, p: &Pilot, w: &dyn World, t: &Tables) -> Out {
        self.old = self.pos;
        let mut out = match self.kind {
            Kind::Boat => self.tick_boat(p, w, t),
            Kind::Strider => {
                let lw = LavaFloor { w, t, feet: self.pos[1] };
                let out = self.tick_living(p, &lw, t);
                self.float_strider(w, t);
                out
            }
            _ => self.tick_living(p, w, t),
        };
        out.stepped_on = self.on_ground.then(|| self.below(t, w, 0.2));
        out
    }

    // ---------- Boat ----------

    fn tick_boat(&mut self, p: &Pilot, w: &dyn World, t: &Tables) -> Out {
        self.boat.update_status(&self.bounding_box(), w, t);
        // Base tick: fluids and currents.
        self.update_fluids(w, t);
        let mut body = BoatBody { pos: self.pos, vel: self.vel, width: self.width, height: self.height };
        self.boat.float(&mut body, 0.04, true, w, t);
        (self.pos, self.vel) = (body.pos, body.vel);
        self.control_boat(&p.controls);
        self.do_move(self.vel, w, t, 0.0);
        // The game runs the pass twice for a boat: with the movements of the tick, then along the
        // straight line from its start (slime and bubbles act twice).
        self.block_effects(w, t);
        self.block_effects(w, t);
        Out { paddles: Some(self.paddles), ..Out::default() }
    }

    fn control_boat(&mut self, c: &Controls) {
        let mut a = 0.0f32;
        if c.left {
            self.boat.rotation -= 1.0;
        }
        if c.right {
            self.boat.rotation += 1.0;
        }
        if c.right != c.left && !c.forward && !c.backward {
            a += 0.005;
        }
        self.yaw += self.boat.rotation;
        if c.forward {
            a += 0.04;
        }
        if c.backward {
            a -= 0.005;
        }
        self.vel[0] += f64::from(sin_t(-self.yaw * DEG) * a);
        self.vel[2] += f64::from(cos_t(self.yaw * DEG) * a);
        self.paddles = ((c.right && !c.left) || c.forward, (c.left && !c.right) || c.forward);
    }

    // ---------- Living mounts ----------

    fn tick_living(&mut self, p: &Pilot, w: &dyn World, t: &Tables) -> Out {
        let mut out = Out::default();
        // Base tick: fluids and currents; lava cushions the fall.
        self.update_fluids(w, t);
        if self.lava_height > 0.0 {
            self.fall_distance *= 0.5;
        }
        // Stop thresholds of the mobs.
        for a in [0, 2] {
            if self.vel[a].abs() < 0.003 {
                self.vel[a] = 0.0;
            }
        }
        if self.vel[1].abs() < 0.003 {
            self.vel[1] = 0.0;
        }
        // Piloted mount: input, setting, speed, movement.
        let input = self.ridden_input(p);
        self.tick_ridden(p, input, w, t, &mut out);
        let speed = self.ridden_speed(p);
        self.travel(input, speed, w, t);
        self.block_effects(w, t);
        // End of the own tick.
        match self.kind {
            Kind::Equine { .. } if !self.standing => self.allow_slide = false,
            Kind::Camel => {
                if !self.standing {
                    self.allow_slide = false;
                }
                let liquid = self.water_height > 0.0 || self.lava_height > 0.0;
                if self.dashing && self.dash_cooldown < 50 && (self.on_ground || liquid) {
                    self.dashing = false;
                }
                if self.dash_cooldown > 0 {
                    self.dash_cooldown -= 1;
                }
            }
            Kind::Nautilus => {
                if self.dashing && self.dash_cooldown < 35 {
                    self.dashing = false;
                }
                if self.dash_cooldown > 0 {
                    self.dash_cooldown -= 1;
                }
            }
            _ => {}
        }
        out
    }

    fn ridden_input(&self, p: &Pilot) -> [f64; 3] {
        let c = &p.controls;
        match self.kind {
            Kind::Equine { .. } | Kind::Camel => {
                if self.kind == Kind::Camel && self.refuse_move {
                    return [0.0; 3];
                }
                if self.on_ground && self.pending_jump == 0.0 && self.standing && !self.allow_slide {
                    return [0.0; 3];
                }
                let side = c.xxa * 0.5;
                let fwd = if c.zza <= 0.0 { c.zza * 0.25 } else { c.zza };
                [f64::from(side), 0.0, f64::from(fwd)]
            }
            Kind::Pig | Kind::Strider => [0.0, 0.0, 1.0],
            Kind::HappyGhast | Kind::Nautilus => {
                let (mut fwd, mut up) = (0.0f32, 0.0f32);
                if c.zza != 0.0 {
                    let mut fl = cos_t(p.pitch * DEG);
                    let mut ul = -sin_t(p.pitch * DEG);
                    if c.zza < 0.0 {
                        fl *= -0.5;
                        ul *= -0.5;
                    }
                    up = ul;
                    fwd = fl;
                }
                if self.kind == Kind::Nautilus {
                    return [f64::from(c.xxa), f64::from(up), f64::from(fwd)];
                }
                if c.jump {
                    up += 0.5;
                }
                let k = f64::from(3.9f32) * self.attrs.flying_speed;
                [f64::from(c.xxa) * k, f64::from(up) * k, f64::from(fwd) * k]
            }
            Kind::Boat => [0.0; 3],
        }
    }

    fn set_rot(&mut self, yaw: f32, pitch: f32) {
        self.yaw = yaw % 360.0;
        self.pitch = pitch % 360.0;
    }

    fn tick_ridden(&mut self, p: &Pilot, input: [f64; 3], w: &dyn World, t: &Tables, out: &mut Out) {
        match self.kind {
            Kind::Equine { .. } | Kind::Camel => {
                if !(self.kind == Kind::Camel && self.refuse_move) {
                    self.set_rot(p.yaw, p.pitch * 0.5);
                }
                if self.on_ground {
                    if self.pending_jump > 0.0 {
                        let a = self.pending_jump;
                        if self.kind == Kind::Camel {
                            self.dash(a, w, t);
                        } else {
                            self.horse_jump(a, input, w, t);
                        }
                    }
                    self.pending_jump = 0.0;
                }
                if self.kind == Kind::Camel && p.controls.zza > 0.0 && self.sitting_still {
                    out.stand_up = true;
                }
            }
            Kind::Pig | Kind::Strider => {
                self.set_rot(p.yaw, p.pitch * 0.5);
                if let Some((n, total)) = &mut self.boost {
                    let was = *n;
                    *n += 1;
                    if was > *total {
                        self.boost = None;
                    }
                }
            }
            Kind::HappyGhast | Kind::Nautilus => {
                let k = if self.kind == Kind::HappyGhast { 0.08 } else { 0.5 };
                let yaw = self.yaw + wrap(p.yaw - self.yaw) * k;
                self.set_rot(yaw, p.pitch * 0.5);
                if self.kind == Kind::Nautilus {
                    if self.pending_jump > 0.0 {
                        let a = self.pending_jump;
                        let look = view_vector(p.yaw, p.pitch);
                        let s = f64::from(if self.water_height > 0.0 { 1.2f32 } else { 0.5 } * a)
                            * self.attrs.movement_speed
                            * f64::from(self.speed_factor(w, t));
                        for (v, l) in self.vel.iter_mut().zip(look) {
                            *v += l * s;
                        }
                        self.dash_cooldown = 40;
                        self.dashing = true;
                    }
                    self.pending_jump = 0.0;
                }
            }
            Kind::Boat => {}
        }
    }

    fn jump_factor(&self, w: &dyn World, t: &Tables) -> f32 {
        let here = Self::state(w, self.block_pos());
        let f = t.jump_factor.get(here as usize).copied().unwrap_or(1.0);
        if f == 1.0 {
            let b = Self::state(w, self.below(t, w, 0.500_001));
            t.jump_factor.get(b as usize).copied().unwrap_or(1.0)
        } else {
            f
        }
    }

    fn jump_power(&self, amount: f32, w: &dyn World, t: &Tables) -> f32 {
        let boost = self.effects.jump_boost.map_or(0.0, |a| 0.1 * (a as f32 + 1.0));
        self.attrs.jump_strength as f32 * amount * self.jump_factor(w, t) + boost
    }

    /// Gravity of the mount: capped at 0.01 while it descends under slow falling.
    fn effective_gravity(&self) -> f64 {
        let g = self.attrs.gravity;
        if self.vel[1] <= 0.0 && self.effects.slow_falling { g.min(0.01) } else { g }
    }

    fn horse_jump(&mut self, a: f32, input: [f64; 3], w: &dyn World, t: &Tables) {
        self.vel[1] = f64::from(self.jump_power(a, w, t));
        if input[2] > 0.0 {
            let (s, c) = (sin_t(self.yaw * DEG), cos_t(self.yaw * DEG));
            self.vel[0] += f64::from(-0.4 * s * a);
            self.vel[2] += f64::from(0.4 * c * a);
        }
    }

    fn dash(&mut self, a: f32, w: &dyn World, t: &Tables) {
        let momentum = f64::from(self.jump_power(1.0, w, t));
        let look = view_vector(self.yaw, self.pitch);
        let dir = crate::flow::normalize([look[0], 0.0, look[2]]);
        let k = f64::from(22.2222f32 * a) * self.attrs.movement_speed * f64::from(self.speed_factor(w, t));
        self.vel[0] += dir[0] * k;
        self.vel[1] += f64::from(1.4285f32 * a) * momentum;
        self.vel[2] += dir[2] * k;
        self.dash_cooldown = 55;
        self.dashing = true;
    }

    fn boost_factor(&self) -> f32 {
        match self.boost {
            Some((n, total)) => 1.0 + 1.15 * crate::sin_t(n as f32 / total as f32 * std::f32::consts::PI),
            None => 1.0,
        }
    }

    fn ridden_speed(&self, p: &Pilot) -> f32 {
        let s = self.attrs.movement_speed;
        match self.kind {
            Kind::Camel => s as f32 + if p.sprinting && self.dash_cooldown == 0 { 0.1 } else { 0.0 },
            Kind::Pig => (s * 0.225 * f64::from(self.boost_factor())) as f32,
            Kind::Strider => {
                (s * f64::from(if self.suffocating { 0.35f32 } else { 0.55 }) * f64::from(self.boost_factor())) as f32
            }
            Kind::Nautilus => (if self.water_height > 0.0 { 0.0325 } else { 0.02 }) * s as f32,
            _ => s as f32,
        }
    }

    /// Acceleration relative to the yaw (`movement.md` § 4.3).
    fn move_relative(&mut self, speed: f32, input: [f64; 3]) {
        let l2i = l2(input);
        if l2i < 1.0e-7 {
            return;
        }
        let mut v = input;
        if l2i > 1.0 {
            let l = l2i.sqrt();
            v = v.map(|c| c / l);
        }
        v = v.map(|c| c * f64::from(speed));
        let (s, c) = (f64::from(sin_t(self.yaw * DEG)), f64::from(cos_t(self.yaw * DEG)));
        self.vel[0] += v[0] * c - v[2] * s;
        self.vel[1] += v[1];
        self.vel[2] += v[2] * c + v[0] * s;
    }

    fn travel(&mut self, mut input: [f64; 3], speed: f32, w: &dyn World, t: &Tables) {
        // Slow falling or levitation: the fall distance restarts from zero.
        if self.effects.slow_falling || self.effects.levitation.is_some() {
            self.fall_distance = 0.0;
        }
        let in_water = self.water_height > 0.0;
        let in_lava = self.lava_height > 0.0;
        match self.kind {
            Kind::HappyGhast => {
                let s = self.attrs.flying_speed as f32 * 5.0 / 3.0;
                self.move_relative(s, input);
                self.do_move(self.vel, w, t, self.step());
                let k = if in_water {
                    f64::from(0.8f32)
                } else if in_lava {
                    0.5
                } else {
                    f64::from(0.91f32)
                };
                self.vel = self.vel.map(|v| v * k);
                return;
            }
            Kind::Camel if self.refuse_move && self.on_ground => {
                self.vel[0] = 0.0;
                self.vel[2] = 0.0;
                input = [0.0, input[1], 0.0];
            }
            _ => {}
        }
        // The fluid at the feet block: the strider stands on lava.
        let here = t.fluids.fluid(Self::state(w, self.block_pos()));
        let stands = self.kind == Kind::Strider && here == Fluid::Lava;
        if (in_water || in_lava) && !stands {
            self.travel_fluid(input, speed, w, t);
        } else {
            self.travel_air(input, speed, w, t);
        }
    }

    fn step(&self) -> f64 {
        self.attrs.step_height.max(1.0)
    }

    /// Occupied climbable block, or an open trapdoor placed on a ladder of the same orientation;
    /// an equine and a happy ghast never climb.
    fn on_climbable(&self, w: &dyn World, t: &Tables) -> bool {
        if matches!(self.kind, Kind::Equine { .. } | Kind::Camel | Kind::HappyGhast) {
            return false;
        }
        let p = self.block_pos();
        let s = Self::state(w, p);
        t.climbable(s) || t.trapdoor_ladder(s, Self::state(w, [p[0], p[1] - 1, p[2]]))
    }

    fn travel_air(&mut self, input: [f64; 3], speed: f32, w: &dyn World, t: &Tables) {
        let fb = if self.on_ground {
            let s = Self::state(w, self.below(t, w, 0.500_001));
            corrected(t.friction.get(s as usize).copied().unwrap_or(0.6), self.attrs.friction_modifier)
        } else {
            1.0
        };
        let a = if self.on_ground {
            if f64::from(fb) > 0.6 { speed * (0.216_000_02 / (fb * fb * fb)) } else { speed }
        } else {
            speed * 0.1
        };
        self.move_relative(a, input);
        if self.on_climbable(w, t) {
            self.fall_distance = 0.0;
            self.vel[0] = self.vel[0].clamp(-0.15, 0.15);
            self.vel[2] = self.vel[2].clamp(-0.15, 0.15);
            self.vel[1] = self.vel[1].max(-0.15);
        }
        self.do_move(self.vel, w, t, self.step());
        // The climbable block is read again where the movement ended, like the game.
        if self.horizontal_collision && self.on_climbable(w, t) {
            self.vel[1] = 0.2;
        }
        let fp = self.below(t, w, 0.500_001);
        // Levitation: towards 0.05 × (amplifier + 1) instead of the gravity.
        if let Some(a) = self.effects.levitation {
            self.vel[1] += (0.05 * f64::from(a + 1) - self.vel[1]) * 0.2;
        } else if w.state(fp[0], fp[1], fp[2]).is_some() {
            self.vel[1] -= self.effective_gravity();
        } else {
            // Unloaded block below: slow fall down to the bottom of the dimension.
            self.vel[1] = if self.pos[1] > f64::from(w.min_y()) { -0.1 } else { 0.0 };
        }
        let air = corrected(0.91, self.attrs.air_drag_modifier);
        let h = f64::from(fb * air);
        self.vel[0] *= h;
        self.vel[2] *= h;
        self.vel[1] *= f64::from(corrected(0.98, self.attrs.air_drag_modifier));
    }

    fn fluid_gravity(&mut self, g: f64, falling: bool) {
        if g == 0.0 {
            return;
        }
        if falling && (self.vel[1] - 0.005).abs() >= 0.003 && (self.vel[1] - g / 16.0).abs() < 0.003 {
            self.vel[1] = -0.003;
        } else {
            self.vel[1] -= g / 16.0;
        }
    }

    fn travel_fluid(&mut self, input: [f64; 3], speed: f32, w: &dyn World, t: &Tables) {
        let falling = self.vel[1] <= 0.0;
        let y0 = self.pos[1];
        let g = self.effective_gravity();
        if self.water_height > 0.0 {
            if self.kind == Kind::Nautilus {
                self.move_relative(speed, input);
                self.do_move(self.vel, w, t, self.step());
                self.vel = self.vel.map(|v| v * 0.9);
                return;
            }
            let mut slow = match self.kind {
                Kind::Equine { water_slowdown, .. } => water_slowdown,
                _ => 0.8,
            };
            let mut a = 0.02f32;
            let mut eff = self.attrs.water_movement_efficiency as f32;
            if !self.on_ground {
                eff *= 0.5;
            }
            if eff > 0.0 {
                slow += (0.546_000_06 - slow) * eff;
                a += (speed - a) * eff;
            }
            self.move_relative(a, input);
            self.do_move(self.vel, w, t, self.step());
            if self.horizontal_collision && self.on_climbable(w, t) {
                self.vel[1] = 0.2;
            }
            self.vel[0] *= f64::from(slow);
            self.vel[1] *= f64::from(0.8f32);
            self.vel[2] *= f64::from(slow);
            self.fluid_gravity(g, falling);
        } else {
            self.move_relative(0.02, input);
            self.do_move(self.vel, w, t, self.step());
            if self.lava_height <= 0.4 {
                self.vel[0] *= 0.5;
                self.vel[1] *= f64::from(0.8f32);
                self.vel[2] *= 0.5;
                self.fluid_gravity(g, falling);
            } else {
                self.vel = self.vel.map(|v| v * 0.5);
            }
            if g != 0.0 {
                self.vel[1] -= g / 4.0;
            }
        }
        // Leaving the fluid.
        if self.horizontal_collision {
            let b = self.bounding_box().offset(
                self.vel[0],
                self.vel[1] + f64::from(0.6f32) - self.pos[1] + y0,
                self.vel[2],
            );
            if is_free(w, &b) {
                self.vel[1] = f64::from(0.3f32);
            }
        }
        // Mount that floats when ridden (jump threshold in fluid 0.4), in water
        // only (fluid tag `entity_floatable`).
        if matches!(self.kind, Kind::Equine { float: true, .. } | Kind::Camel) && self.water_height > 0.4 {
            self.vel[1] += f64::from(0.04f32);
        }
    }

    /// Strider in lava: carried if above the supporting surface, otherwise it rises.
    fn float_strider(&mut self, w: &dyn World, t: &Tables) {
        if self.lava_height <= 0.0 {
            return;
        }
        let p = self.block_pos();
        let above = t.fluids.fluid(Self::state(w, [p[0], p[1] + 1, p[2]]));
        if self.pos[1] > f64::from(p[1]) + 0.5 - 1.0e-5 && above != Fluid::Lava {
            self.on_ground = true;
        } else {
            self.vel = [self.vel[0] * 0.5, self.vel[1] * 0.5 + 0.05, self.vel[2] * 0.5];
        }
    }

    // ---------- Common ----------

    /// Fluids touched, and their current (the nautilus is not pushed).
    fn update_fluids(&mut self, w: &dyn World, t: &Tables) {
        let (b, pushed) = (self.bounding_box(), self.kind != Kind::Nautilus);
        let (water, lava, _) =
            crate::scan_fluids_entity(w, t, &b, self.pos, self.pos[1], pushed, self.fast_lava, &mut self.vel);
        self.water_height = water;
        self.lava_height = lava;
        if water > 0.0 && self.is_living() {
            self.fall_distance = 0.0;
        }
    }

    fn speed_factor(&self, w: &dyn World, t: &Tables) -> f32 {
        let here = Self::state(w, self.block_pos());
        let mut f = t.speed_factor.get(here as usize).copied().unwrap_or(1.0);
        if !t.speed_factor_here_only(here) && f == 1.0 {
            let b = Self::state(w, self.below(t, w, 0.500_001));
            f = t.speed_factor.get(b as usize).copied().unwrap_or(1.0);
        }
        if self.is_living() {
            let e = self.attrs.movement_efficiency as f32;
            f + (1.0 - f) * e
        } else {
            f
        }
    }

    /// Movement with collisions (`movement.md` § 6), flags, bounce and speed factor.
    fn do_move(&mut self, mut d: [f64; 3], w: &dyn World, t: &Tables, step: f64) {
        if l2(self.stuck) > 1.0e-7 {
            d = std::array::from_fn(|a| d[a] * self.stuck[a]);
            self.stuck = [0.0; 3];
            self.vel = [0.0; 3];
        }
        let start = self.bounding_box();
        let m = collide::resolve(w, &start, d, self.on_ground, step);
        if l2(m) > 1.0e-7 || l2(d) - l2(m) < 1.0e-7 {
            // A fast fall through water or a fall-cancelling block within this move restarts the
            // fall from zero, before the landing.
            if self.fall_distance != 0.0 && crate::move_resets_fall(w, t, self.pos, m, |_| false) {
                self.fall_distance = 0.0;
            }
            let from = self.pos;
            for (p, v) in self.pos.iter_mut().zip(m) {
                *p += v;
            }
            self.moves.push((from, self.pos, Some(d)));
        }
        let cx = (d[0] - m[0]).abs() >= 1.0e-5;
        let cz = (d[2] - m[2]).abs() >= 1.0e-5;
        self.horizontal_collision = cx || cz;
        self.vertical_collision = d[1] != m[1];
        self.on_ground = self.vertical_collision && d[1] < 0.0;
        self.support = if self.on_ground { support_of(w, &self.bounding_box(), self.pos) } else { None };
        // Fall (the boat also remembers the last vertical speed).
        if self.kind == Kind::Boat {
            self.boat.remember_vertical_speed(self.vel[1]);
            let below = Self::state(w, [self.block_pos()[0], self.block_pos()[1] - 1, self.block_pos()[2]]);
            if self.on_ground {
                self.fall_distance = 0.0;
            } else if t.fluids.fluid(below) != Fluid::Water && m[1] < 0.0 {
                self.fall_distance -= m[1];
            }
        } else if self.kind == Kind::Strider && self.lava_height > 0.0 {
            self.fall_distance = 0.0; // a strider in lava never falls
        } else if self.kind != Kind::HappyGhast {
            // Out of water until then, the fluids are read again where the movement ended; the
            // descent of this movement counts out of water, before the landing.
            if self.water_height <= 0.0 {
                self.update_fluids(w, t);
                if m[1] < 0.0 && self.water_height <= 0.0 {
                    self.fall_distance -= m[1];
                }
            }
            if self.on_ground {
                if self.fall_distance > 0.0 {
                    self.landed_on = Some((self.below(t, w, 0.2), self.fall_distance));
                }
                self.fall_distance = 0.0;
            }
        }
        if (d[1].abs() > 0.0 && self.vertical_collision) || self.horizontal_collision {
            self.restitute(cx, cz, m, w, t);
        }
        let f = f64::from(self.speed_factor(w, t));
        self.vel[0] *= f;
        self.vel[2] *= f;
    }

    /// The block it stands on (slime holds it back) then the blocks its movements crossed since the
    /// last pass, those without a movement being the line from its place at the start of the tick.
    fn block_effects(&mut self, w: &dyn World, t: &Tables) {
        if self.on_ground {
            let vy = self.vel[1].abs();
            if vy < 0.1 && t.inside(Self::state(w, self.below(t, w, 0.2))) == inside::SLIME {
                let k = 0.4 + vy * 0.2;
                self.vel[0] *= k;
                self.vel[2] *= k;
            }
        }
        let (mut moves, mut seen) = (std::mem::take(&mut self.moves), std::mem::take(&mut self.seen));
        match moves.last() {
            None => moves.push((self.old, self.pos, None)),
            Some(l) if l2(sub(l.1, self.pos)) > f64::from(9.999_999_4e-11f32) => moves.push((l.1, self.pos, None)),
            _ => {}
        }
        let (r, height) = (self.width / 2.0, self.height);
        let box_at = |p: [f64; 3]| Aabb { min: [p[0] - r, p[1], p[2] - r], max: [p[0] + r, p[1] + height, p[2] + r] };
        each_crossed_block(&moves, box_at, &mut seen, w, t, |k, c, precise| self.inside_effect(k, c, precise, w, t));
        moves.clear();
        (self.moves, self.seen) = (moves, seen);
    }

    fn inside_effect(&mut self, k: u8, c: [i32; 3], precise: bool, w: &dyn World, t: &Tables) {
        let living = self.is_living();
        let stuck = match k {
            inside::WEB if living && self.effects.weaving => [0.5, 0.25, 0.5],
            inside::WEB => [0.25, f64::from(0.05f32), 0.25],
            // Berries only hold the living; powder snow holds them by their feet.
            inside::BERRY_BUSH if living => [f64::from(0.8f32), 0.75, f64::from(0.8f32)],
            inside::POWDER_SNOW if !living || t.inside(Self::state(w, self.block_pos())) == inside::POWDER_SNOW => {
                [f64::from(0.9f32), 1.5, f64::from(0.9f32)]
            }
            inside::HONEY => {
                if let Some(v) = crate::honey_slide(self.pos, self.vel, self.on_ground, self.width as f32, c) {
                    self.vel = v;
                    self.fall_distance = 0.0;
                }
                return;
            }
            inside::BUBBLE_COLUMN | BUBBLES_DOWN if precise => {
                let up = Self::state(w, [c[0], c[1] + 1, c[2]]);
                let open = t.shape(up).is_empty() && t.fluids.fluid(up) == Fluid::None;
                // At the surface of a column a boat is not pushed: the server throws it later.
                let vy = self.vel[1];
                self.vel[1] = match (open, k == BUBBLES_DOWN) {
                    (true, _) if !living => vy,
                    (true, true) => (vy - 0.03).max(-0.9),
                    (true, false) => (vy + 0.1).min(1.8),
                    (false, true) => (vy - 0.03).max(-0.3),
                    (false, false) => (vy + 0.06).min(0.7),
                };
                if !open {
                    self.fall_distance = 0.0;
                }
                return;
            }
            _ => return,
        };
        self.fall_distance = 0.0;
        self.stuck = stuck;
    }

    /// Stop on the blocked axes, or bounce. A step-up beside a wall counts as a vertical impact with
    /// a zero vertical speed: with a bounciness above 0 the result is not finite, and the game
    /// refuses such a velocity as a whole (the current one stays, horizontal axes included).
    fn restitute(&mut self, cx: bool, cz: bool, m: [f64; 3], w: &dyn World, t: &Tables) {
        let v = self.vel;
        let mut out = v;
        let mut r = if self.is_living() { self.attrs.bounciness } else { 0.0 };
        if cx {
            out[0] = -v[0] * r;
        }
        if cz {
            out[2] = -v[2] * r;
        }
        if self.vertical_collision {
            let g = if self.is_living() { self.effective_gravity() } else { 0.04 };
            if self.on_ground {
                let s = Self::state(w, self.below(t, w, 0.2));
                r = if -v[1] > g && !t.suppresses_bounce(s) {
                    // A non-living entity (boat, raft) only gives back 0.8 of the block's momentum.
                    let mut block = t.bounce.get(s as usize).copied().unwrap_or(0.0);
                    if !self.is_living() {
                        block *= 0.8;
                    }
                    r.max(f64::from(block))
                } else {
                    0.0
                };
            }
            let (gc, drag) = if r > 0.0 {
                let p = m[1] / v[1];
                let air = if self.is_living() { f64::from(corrected(0.98, self.attrs.air_drag_modifier)) } else { 1.0 };
                (p * g, 1.0 + p * (air - 1.0))
            } else {
                (0.0, 1.0)
            };
            out[1] = (gc - v[1]) * drag * r;
        }
        if out.iter().all(|c| c.is_finite()) {
            self.vel = out;
        }
    }
}

/// World seen by the strider: a lava source with no lava above carries a half-slab when
/// its feet are above it (§ 3.5).
struct LavaFloor<'a> {
    w: &'a dyn World,
    t: &'a Tables,
    feet: f64,
}

impl LavaFloor<'_> {
    /// The half-slab over the lava source `state` at `p` with no lava above, feet above it.
    fn push_lava_floor(&self, state: Option<u32>, p: [i32; 3], out: &mut Vec<Aabb>) {
        let s = state.unwrap_or(0);
        let f = &self.t.fluids;
        if f.fluid(s) == Fluid::Lava
            && f.source.get(s as usize).copied().unwrap_or(false)
            && self.feet > f64::from(p[1]) + 0.5 - 1.0e-5
            && f.fluid(self.w.state(p[0], p[1] + 1, p[2]).unwrap_or(0)) != Fluid::Lava
        {
            out.push(Aabb { min: [0.0; 3], max: [1.0, 0.5, 1.0] });
        }
    }
}

impl World for LavaFloor<'_> {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.w.state(x, y, z)
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        let big = self.w.collision(x, y, z, out);
        self.push_lava_floor(self.w.state(x, y, z), [x, y, z], out);
        big
    }

    fn states_in(&self, first: [i32; 3], last: [i32; 3], out: &mut [u32]) -> bool {
        self.w.states_in(first, last, out)
    }

    fn collision_of_state(&self, state: Option<u32>, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        let big = self.w.collision_of_state(state, x, y, z, out);
        self.push_lava_floor(state, [x, y, z], out);
        big
    }

    fn border(&self) -> Option<&crate::WorldBorder> {
        self.w.border()
    }

    fn asker_position(&self) -> Option<[f64; 2]> {
        self.w.asker_position()
    }

    fn entity_colliders(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.w.entity_colliders(area, out);
    }

    fn moving_collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        self.w.moving_collision(x, y, z, out)
    }

    fn min_y(&self) -> i32 {
        self.w.min_y()
    }

    /// The half-slab over a lava source stays inside the cell.
    fn shape_reach(&self, lo: [i32; 3], hi: [i32; 3]) -> Aabb {
        self.w.shape_reach(lo, hi).union(&Aabb::UNIT)
    }
}

#[cfg(test)]
mod tests;
