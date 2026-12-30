//! Local player physics, faithful to the official game (`docs/specs/movement.md`).
//! Independent of rendering and network: the world is seen through the [`World`] trait.
//!
//! Covered: inputs and "square" correction, sprint (double tap, conditions), sneaking
//! and caution at the edge, jump and delay, ground / air (friction, acceleration, gravity,
//! drag), creative flight (double tap, ascent, descent), per-axis collisions with
//! step-up, supporting block, climbable blocks, speed and jump factors,
//! water and lava (detection, swimming, movement, exit).
//! Not yet: bounces (slime, beds), slowing blocks (cobwebs…), current push,
//! push between entities, glider. Tracked effects: jump boost, levitation, slow
//! falling, dolphin's grace, blindness; postures (crawling) and exit from suffocating blocks.

pub mod body;
pub mod border;
pub mod collide;
mod fall;
mod flow;
pub mod lid;
pub mod mounts;
pub mod piston;
pub mod ray;

pub use border::WorldBorder;
pub use flow::{Fluid, FluidTables, normalize};

use hashbrown::HashMap;

use rc_data::{VersionData, inside};

pub use collide::is_free;
pub use fall::{CrossedByFall, crossed_by_fall, fall_after, forgets_fall};

/// Axis-aligned box (`f64`, like the game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb {
    /// Unbounded box: holds every box.
    pub const EVERYWHERE: Aabb = Aabb { min: [f64::NEG_INFINITY; 3], max: [f64::INFINITY; 3] };
    /// The unit cube of a cell.
    pub const UNIT: Aabb = Aabb { min: [0.0; 3], max: [1.0; 3] };
    /// Empty reach: inverted box that overlaps nothing.
    pub const NOTHING: Aabb = Aabb { min: [f64::INFINITY; 3], max: [f64::NEG_INFINITY; 3] };

    /// Smallest box holding both.
    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: std::array::from_fn(|a| self.min[a].min(o.min[a])),
            max: std::array::from_fn(|a| self.max[a].max(o.max[a])),
        }
    }

    pub fn offset(&self, x: f64, y: f64, z: f64) -> Aabb {
        Aabb {
            min: [self.min[0] + x, self.min[1] + y, self.min[2] + z],
            max: [self.max[0] + x, self.max[1] + y, self.max[2] + z],
        }
    }

    /// Extent towards a movement (the side matching the sign of each component).
    pub fn expand_towards(&self, d: [f64; 3]) -> Aabb {
        let mut b = *self;
        for ((lo, hi), v) in b.min.iter_mut().zip(b.max.iter_mut()).zip(d) {
            if v < 0.0 {
                *lo += v;
            } else {
                *hi += v;
            }
        }
        b
    }

    /// Grown by `by` on each side of each axis.
    pub fn inflate(&self, by: [f64; 3]) -> Aabb {
        Aabb {
            min: std::array::from_fn(|a| self.min[a] - by[a]),
            max: std::array::from_fn(|a| self.max[a] + by[a]),
        }
    }

    pub fn deflate(&self, e: f64) -> Aabb {
        Aabb { min: self.min.map(|v| v + e), max: self.max.map(|v| v - e) }
    }

    pub fn intersects(&self, o: &Aabb) -> bool {
        (0..3).all(|a| self.min[a] < o.max[a] && self.max[a] > o.min[a])
    }
}

/// View of the world for the physics.
pub trait World {
    /// State of the block; `None` if its chunk is not loaded.
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32>;
    /// Local collision boxes (0..1) of this block into `out`; returns true if the shape
    /// overflows the unit cube (fences, walls…).
    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool;
    /// World border (none by default).
    fn border(&self) -> Option<&WorldBorder> {
        None
    }
    /// Where (x, z) the entity the search is made for stands: the border counts only when that
    /// entity is close to it ([`WorldBorder::close_to`]). `None` (the default): the centre of the
    /// entity's own box, the box a free-room test is given or the one a movement starts from.
    fn asker_position(&self) -> Option<[f64; 2]> {
        None
    }
    /// Boxes of the "solid" entities for the one that moves (boats, shulkers, happy ghast…)
    /// that touch `area` (inflated by 1e-7), added to `out`; none by default.
    fn entity_colliders(&self, _area: &Aabb, _out: &mut Vec<Aabb>) {}
    /// Cell on two edges of the searched zone: only a piston moving block counts there;
    /// its shape goes into `out` (returns true if there is one). None by default.
    fn moving_collision(&self, _x: i32, _y: i32, _z: i32, _out: &mut Vec<Aabb>) -> bool {
        false
    }
    /// A shulker box that is not closed at (x, y, z): from its opening on, it no longer
    /// suffocates. None by default.
    fn open_lid(&self, _x: i32, _y: i32, _z: i32) -> bool {
        false
    }
    /// Bottom of the dimension's world (−64 by default).
    fn min_y(&self) -> i32 {
        -64
    }
    /// Local box (relative to a cell) holding every box that `collision` and `moving_collision`
    /// can give for the cells `lo..=hi`: the collision walk skips the cells whose boxes cannot
    /// reach the searched zone. Unbounded by default (every cell is read); an envelope that
    /// adds shapes returns the union of its own and those of the world it wraps.
    fn shape_reach(&self, _lo: [i32; 3], _hi: [i32; 3]) -> Aabb {
        Aabb::EVERYWHERE
    }
    /// States of the cells `first..=last` into `out` (x fastest, then z, then y; [`UNLOADED`]
    /// where `state` gives `None`), exactly as `state` gives them one by one, for a world that
    /// finds a column once for all its cells; false (the default) for a world read cell by cell,
    /// `out` then untouched. `out` holds exactly the cells of the span.
    fn states_in(&self, _first: [i32; 3], _last: [i32; 3], _out: &mut [u32]) -> bool {
        false
    }
    /// `collision` of the cell (x, y, z) whose state the walk already read through `states_in`
    /// (`None`: unloaded). The default reads it again.
    fn collision_of_state(&self, _state: Option<u32>, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        self.collision(x, y, z, out)
    }
}

/// State written by `World::states_in` for an unloaded cell (no state is that high).
pub const UNLOADED: u32 = u32::MAX;

/// The world as seen by a player's collision searches: scaffolding and powder
/// snow have a shape that depends on it (feet height, Shift, fall, boots); the rest
/// is read as is.
pub struct CtxWorld<'a> {
    pub w: &'a dyn World,
    pub t: &'a Tables,
    /// Bottom of the player's box.
    pub bottom: f64,
    /// Shift held: the player goes down.
    pub descending: bool,
    /// Fall distance.
    pub fall: f64,
    /// Leather boots on the feet.
    pub boots: bool,
    /// Where the player stands (x, z): the border counts from there, whatever box is tested.
    pub asker: [f64; 2],
}

/// Unstable scaffolding: 2/16 slab at the foot of the block.
const SCAFFOLDING_BOTTOM: Aabb = Aabb { min: [0.0; 3], max: [1.0, 0.125, 1.0] };

impl<'a> CtxWorld<'a> {
    /// The world as a server looks at it to tell whether a movement ends in a new obstacle:
    /// scaffolding and powder snow never are one.
    pub fn without_passable_shapes(w: &'a dyn World, t: &'a Tables) -> Self {
        let asker = w.asker_position().unwrap_or_default();
        CtxWorld { w, t, bottom: f64::NEG_INFINITY, descending: false, fall: 0.0, boots: false, asker }
    }

    /// Feet above the top `top` of a shape (within 1e-5, in `f32` like the game).
    fn above(&self, top: f64) -> bool {
        self.bottom > top - f64::from(1.0e-5f32)
    }

    /// Collision of a cell of row `y` holding `state`, as the player sees it; `world` gives the
    /// wrapped world's own collision for the other states.
    fn player_collision(&self, state: Option<u32>, y: i32, out: &mut Vec<Aabb>, world: impl FnOnce(&mut Vec<Aabb>) -> bool) -> bool {
        let Some(s) = state else { return false };
        let k = self.t.special.of(s);
        let fy = f64::from(y);
        match k & 0x0F {
            // Platform (extracted shape) if one is above without going down; otherwise, for an
            // unstable scaffolding in the air, the bottom slab if one is above its base.
            SP_SCAFFOLDING => {
                if self.above(fy + 1.0) && !self.descending {
                    self.t.collision(s, out);
                } else if k & SP_FLAG != 0 && k & SP_BOTTOM != 0 && self.above(fy) {
                    out.push(SCAFFOLDING_BOTTOM);
                }
                false
            }
            // Powder snow: cushions a fall of more than 2.5 blocks (0.9 shape); carries a
            // walker in leather boots above that does not go down; otherwise it is passed through.
            SP_POWDER_SNOW => {
                if self.fall > 2.5 {
                    out.push(Aabb { min: [0.0; 3], max: [1.0, f64::from(0.9f32), 1.0] });
                } else if self.boots && self.above(fy + 1.0) && !self.descending {
                    out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
                }
                false
            }
            _ => world(out),
        }
    }
}

impl World for CtxWorld<'_> {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.w.state(x, y, z)
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        self.player_collision(self.w.state(x, y, z), y, out, |out| self.w.collision(x, y, z, out))
    }

    fn states_in(&self, first: [i32; 3], last: [i32; 3], out: &mut [u32]) -> bool {
        self.w.states_in(first, last, out)
    }

    /// The state the walk read serves both the player's rules and the wrapped world (one read
    /// per cell instead of two).
    fn collision_of_state(&self, state: Option<u32>, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        self.player_collision(state, y, out, |out| self.w.collision_of_state(state, x, y, z, out))
    }

    fn border(&self) -> Option<&WorldBorder> {
        self.w.border()
    }

    fn asker_position(&self) -> Option<[f64; 2]> {
        Some(self.asker)
    }

    fn entity_colliders(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.w.entity_colliders(area, out);
    }

    fn moving_collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        self.w.moving_collision(x, y, z, out)
    }

    fn open_lid(&self, x: i32, y: i32, z: i32) -> bool {
        self.w.open_lid(x, y, z)
    }

    fn min_y(&self) -> i32 {
        self.w.min_y()
    }

    /// The scaffolding shapes (platform from the tables, bottom slab) and the powder snow ones all
    /// stay inside the unit cube (`scaffolding_shapes_stay_in_their_cell`).
    fn shape_reach(&self, lo: [i32; 3], hi: [i32; 3]) -> Aabb {
        self.w.shape_reach(lo, hi).union(&Aabb::UNIT)
    }
}

/// Look direction: tabulated sines, `f32` components.
pub fn view_vector(pitch: f32, yaw: f32) -> [f64; 3] {
    let (xr, yr) = (pitch * DEG, -yaw * DEG);
    let (yc, ys, xc, xs) = (cos_t(yr), sin_t(yr), cos_t(xr), sin_t(xr));
    [f64::from(ys * xc), f64::from(-xs), f64::from(yc * xc)]
}

/// Velocity a riptide trident of `strength` adds to its player along its look, in `f32`.
pub fn riptide_push(yaw: f32, pitch: f32, strength: f32) -> [f64; 3] {
    let (yr, xr) = (yaw * DEG, pitch * DEG);
    let d = [-sin_t(yr) * cos_t(xr), -sin_t(xr), cos_t(yr) * cos_t(xr)];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    d.map(|c| f64::from(c * (strength / dist)))
}

/// Slide along a honey block at `c`: speed after the slide, `None` if the entity does not
/// slide (on the ground, above the block, not fast enough downwards, or not against a side
/// face). Common to the physics engine's entities and the integrated server's projectiles.
pub fn honey_slide(pos: [f64; 3], vel: [f64; 3], on_ground: bool, width: f32, c: [i32; 3]) -> Option<[f64; 3]> {
    let old = |vy: f64| vy / f64::from(0.98f32) + 0.08;
    let new = |vy: f64| (vy - 0.08) * f64::from(0.98f32);
    if !slides_down_honey(pos, old(vel[1]), on_ground, width, c) {
        return None;
    }
    let o = old(vel[1]);
    // Factor 1 outside braking: multiplying by 1 returns the exact value.
    let k = if o < -0.13 { -0.05 / o } else { 1.0 };
    Some([vel[0] * k, new(-0.05), vel[2] * k])
}

/// An entity of width `width` at `pos` slides down along the side of the honey block at `c`:
/// off the ground, not above the block's top, falling (`old_vy`, its vertical speed before
/// drag and gravity, under −0.08) and against a side face rather than over the block.
pub fn slides_down_honey(pos: [f64; 3], old_vy: f64, on_ground: bool, width: f32, c: [i32; 3]) -> bool {
    let reach = 0.4375 + f64::from(width / 2.0);
    !on_ground
        && pos[1] <= f64::from(c[1]) + 0.9375 - 1.0e-7
        && old_vy < -0.08
        && ((f64::from(c[0]) + 0.5 - pos[0]).abs() + 1.0e-7 > reach
            || (f64::from(c[2]) + 0.5 - pos[2]).abs() + 1.0e-7 > reach)
}

/// Boxes of `boxes` that touch `area` inflated by 1e-7 (the game's search rule for solid
/// entities; nothing if the zone is tiny).
pub fn entity_boxes_in(boxes: &[Aabb], area: &Aabb, out: &mut Vec<Aabb>) {
    let Some(zone) = entity_search_zone(area) else { return };
    out.extend(boxes.iter().filter(|b| b.intersects(&zone)));
}

/// Zone in which the game looks for the solid entities that meet `area`: `area` inflated by 1e-7,
/// so a simple contact counts; `None` when the mean side of `area` is under 1e-7 (no search).
/// Shared by the client's and the server's searches.
pub fn entity_search_zone(area: &Aabb) -> Option<Aabb> {
    let size = (0..3).map(|a| area.max[a] - area.min[a]).sum::<f64>() / 3.0;
    if size < 1.0e-7 {
        return None;
    }
    Some(Aabb { min: area.min.map(|v| v - 1.0e-7), max: area.max.map(|v| v + 1.0e-7) })
}

// ---------- Tabulated sine ----------

/// The game's tabulated sine of a float angle (the table shared by every crate).
#[inline]
pub fn sin_t(a: f32) -> f32 {
    rc_data::java_math::sin(f64::from(a))
}

#[inline]
pub fn cos_t(a: f32) -> f32 {
    rc_data::java_math::cos(f64::from(a))
}

const DEG: f32 = std::f32::consts::PI / 180.0;

/// Sign as the game computes it: ±1, but a zero (of either sign) and NaN are returned as they
/// are, where Rust's `f64::signum` gives ±1 for a zero.
#[inline]
pub fn signum(v: f64) -> f64 {
    if v == 0.0 || v.is_nan() { v } else { 1.0f64.copysign(v) }
}

#[cfg(test)]
#[test]
fn signum_keeps_zeros_and_nan() {
    assert_eq!(signum(0.0).to_bits(), 0.0f64.to_bits());
    assert_eq!(signum(-0.0).to_bits(), (-0.0f64).to_bits());
    assert!(signum(f64::NAN).is_nan());
    assert_eq!((signum(-3.5), signum(1e-300), signum(f64::INFINITY)), (-1.0, 1.0, 1.0));
}

// ---------- Per-state data ----------

/// Per-state tables and tags useful to the physics.
pub struct Tables {
    shapes: Vec<Vec<Aabb>>,
    /// Top of the collision shape per state (`f64::NEG_INFINITY`: empty shape); empty in the
    /// synthetic test tables (falls back to the shape).
    top: Vec<f64>,
    oversized: Vec<bool>,
    /// Smallest local box holding the unit cube and every collision box of the states
    /// ([`Tables::shape_reach`]); unbounded in the synthetic test tables.
    shape_reach: Aabb,
    /// Same for the states whose shape stays in its cell sideways and below
    /// ([`Tables::common_shape_reach`]).
    common_shape_reach: Aabb,
    /// Extent of the collision shape per state; empty in the synthetic test tables.
    shape_extent: Vec<ShapeExtent>,
    pub friction: Vec<f32>,
    pub speed_factor: Vec<f32>,
    pub jump_factor: Vec<f32>,
    pub fluids: FluidTables,
    /// Bounce restitution per state.
    pub bounce: Vec<f32>,
    /// Effect per state (`rc_data::inside`), downward bubble column coded `BUBBLES_DOWN`.
    inside: Vec<u8>,
    block: Vec<u16>,
    /// Blocks (indices) per block tag, once the tags are received.
    climbable: Vec<bool>,
    support_keep: Vec<u8>,
    /// Blocks of the `minecraft:suppresses_bounce` tag.
    no_bounce: Vec<bool>,
    /// Index of the lily pad block (ignored by the boats' friction), `u16::MAX` if it is missing.
    lily_pad: u16,
    /// Suffocation rule per state ([`SUFF_NEVER`], [`SUFF_ALWAYS`], [`SUFF_TAG`]).
    suff_rule: Vec<u8>,
    /// Suffocating state, once the tags are received.
    suffocating: Vec<bool>,
    /// Air blocks (air, cave air, void air), per block.
    air: Vec<bool>,
    /// States with collision or climbing that depends on the player (scaffolding, powder snow, trapdoor,
    /// ladder, water), tag `minecraft:can_glide_through`.
    special: Special,
    /// Pistons: bases, heads, moving blocks, slime and honey.
    piston: piston::PistonStates,
}

/// Where the collision shape of a state lies, for the collision walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeExtent {
    /// No collision box.
    Empty,
    /// Boxes within their cell sideways and below (they may rise above it, like fences).
    InCell,
    /// A box leaves the cell sideways or below (piston heads, pitcher crops in 26.3).
    Spills,
}

impl ShapeExtent {
    fn of(shape: &[Aabb]) -> ShapeExtent {
        let spills = |b: &Aabb| b.min.iter().any(|&v| v < 0.0) || b.max[0] > 1.0 || b.max[2] > 1.0;
        match shape {
            [] => ShapeExtent::Empty,
            _ if shape.iter().any(spills) => ShapeExtent::Spills,
            _ => ShapeExtent::InCell,
        }
    }
}

/// Per-state data of the blocks with player-specific rules; empty by default (no case).
#[derive(Debug, Clone, Default)]
pub struct Special {
    /// Per state: kind (`SP_*`, 4 low bits) and properties (4 high bits).
    kind: Vec<u8>,
    /// Per block: tag `minecraft:can_glide_through`.
    glide_through: Vec<bool>,
    /// Per state: what it does to a fall onto it (`FALL_*`).
    fall: Vec<u8>,
}

/// What landing on a block does to the fall ([`Tables::fall_rule`]), before anything of the
/// entity that falls (safe distance, multiplier, immunity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FallRule {
    /// Fall damage from this distance, with this factor and this damage type.
    Damage(f64, f64, &'static str),
    /// Powder snow: no damage; from 4 blocks the living play their small fall sound, the big one
    /// from 7.
    Snow,
    /// Nothing at all (slime under an entity that cancels the bounce).
    Nothing,
}

const FALL_ORDINARY: u8 = 0;
/// Hay and honey: a fifth of the damage.
const FALL_FIFTH: u8 = 1;
/// Beds and shelf fungus: half the distance.
const FALL_HALF: u8 = 2;
/// Tip of an upward pointed dripstone or icicle.
const FALL_TIP: u8 = 3;
const FALL_SLIME: u8 = 4;
const FALL_SNOW: u8 = 5;

/// Fall kind (`FALL_*`) of a block state: name without its namespace, properties.
fn fall_kind<'a>(name: &str, prop: impl Fn(&str) -> Option<&'a str>) -> u8 {
    match name {
        "powder_snow" => FALL_SNOW,
        "slime_block" => FALL_SLIME,
        "hay_block" | "honey_block" => FALL_FIFTH,
        "pointed_dripstone" | "icicle" if prop("vertical_direction") == Some("up") && prop("thickness") == Some("tip") => FALL_TIP,
        "shelf_mushroom" => FALL_HALF,
        _ if name.ends_with("_bed") => FALL_HALF,
        _ => FALL_ORDINARY,
    }
}

const SP_WATER: u8 = 1;
const SP_SCAFFOLDING: u8 = 2;
const SP_POWDER_SNOW: u8 = 3;
const SP_TRAPDOOR: u8 = 4;
const SP_LADDER: u8 = 5;
/// End portal or gateway.
const SP_END_PORTAL: u8 = 6;
/// Scaffolding: `bottom=true`.
const SP_BOTTOM: u8 = 0x10;
/// Scaffolding: non-zero `distance`; trapdoor: open.
const SP_FLAG: u8 = 0x20;

impl Special {
    fn new(d: &VersionData) -> Self {
        let kind = (0..d.states.len() as u32)
            .map(|id| {
                let Some(b) = d.block_of(id) else { return 0 };
                let name = b.name.trim_start_matches("minecraft:");
                let prop = |k: &str| d.state_properties(id).find(|p| p.0 == k).map(|p| p.1);
                let facing = match prop("facing") {
                    Some("south") => 1u8,
                    Some("west") => 2,
                    Some("east") => 3,
                    _ => 0,
                } << 6;
                match name {
                    "water" => SP_WATER,
                    "scaffolding" => {
                        SP_SCAFFOLDING
                            | if prop("bottom") == Some("true") { SP_BOTTOM } else { 0 }
                            | if prop("distance").is_some_and(|v| v != "0") { SP_FLAG } else { 0 }
                    }
                    "powder_snow" => SP_POWDER_SNOW,
                    "end_portal" | "end_gateway" => SP_END_PORTAL,
                    "ladder" => SP_LADDER | facing,
                    _ if name.ends_with("_trapdoor") => {
                        SP_TRAPDOOR | facing | if prop("open") == Some("true") { SP_FLAG } else { 0 }
                    }
                    _ => 0,
                }
            })
            .collect();
        let fall = (0..d.states.len() as u32)
            .map(|id| {
                let prop = |k: &str| d.state_properties(id).find(|p| p.0 == k).map(|p| p.1);
                d.block_of(id).map_or(FALL_ORDINARY, |b| fall_kind(b.name.trim_start_matches("minecraft:"), prop))
            })
            .collect();
        Special { kind, glide_through: vec![false; d.blocks.len()], fall }
    }

    fn of(&self, s: u32) -> u8 {
        self.kind.get(s as usize).copied().unwrap_or(0)
    }
}

const SUFF_NEVER: u8 = 0;
const SUFF_ALWAYS: u8 = 1;
/// Suffocates if the block carries the `minecraft:causes_suffocation` tag (full shape already checked).
const SUFF_TAG: u8 = 2;

/// Suffocation rule of a state: never for glasses, foliage, mangrove roots,
/// copper grates and the moving piston; always for farmland, soul
/// sand, dirt path, mud and shulker boxes (held closed); piston only
/// retracted; otherwise the tag, and only for a full collision shape.
fn suff_rule(name: &str, extended: bool, full: bool) -> u8 {
    let name = name.trim_start_matches("minecraft:");
    let never = name == "glass"
        || name == "tinted_glass"
        || name.ends_with("_stained_glass")
        || name.ends_with("leaves")
        || name == "mangrove_roots"
        || name.ends_with("copper_grate")
        || name == "moving_piston";
    if never {
        SUFF_NEVER
    } else if matches!(name, "farmland" | "soul_sand" | "dirt_path" | "mud") || name.ends_with("shulker_box") {
        SUFF_ALWAYS
    } else if matches!(name, "piston" | "sticky_piston") {
        if extended { SUFF_NEVER } else { SUFF_ALWAYS }
    } else if full {
        SUFF_TAG
    } else {
        SUFF_NEVER
    }
}

/// Supporting block kept under the feet (`Tables::support_keep`, bits): fence (tag
/// `minecraft:fences`, only for an offset ≤ 0.5), wall (tag `minecraft:walls`),
/// fence gate (kind of the block, insensitive to tags as in the game).
const KEEP_FENCE: u8 = 1;
const KEEP_WALL: u8 = 2;
const KEEP_GATE: u8 = 4;

/// The game's fence gates (wood, bamboo, Nether): all and only those named `*_fence_gate`.
fn is_fence_gate(name: &str) -> bool {
    name.ends_with("_fence_gate")
}

/// Largest `max[1]` of the boxes (same fold as the old walk of a copy of the shape).
fn top_of(shape: &[Aabb]) -> Option<f64> {
    shape.iter().map(|b| b.max[1]).fold(None, |m, y| Some(m.map_or(y, |m: f64| m.max(y))))
}

/// Bubble column that pulls downwards (the rest follows `rc_data::inside`).
const BUBBLES_DOWN: u8 = 0x80 | inside::BUBBLE_COLUMN;

impl Tables {
    pub fn new(d: &VersionData) -> Self {
        let shape = |i: u16| -> Vec<Aabb> { d.shape(i).iter().map(|b| Aabb { min: b.min, max: b.max }).collect() };
        let shapes: Vec<Vec<Aabb>> = d.states.iter().map(|s| shape(s.collision)).collect();
        let oversized = shapes
            .iter()
            .map(|v| v.iter().any(|b| b.min.iter().any(|&c| c < 0.0) || b.max.iter().any(|&c| c > 1.0)))
            .collect();
        let per_block = |f: &dyn Fn(&rc_data::BlockInfo) -> f32| -> Vec<f32> {
            d.states.iter().map(|s| f(&d.blocks[s.block as usize])).collect()
        };
        let top = shapes.iter().map(|v| top_of(v).unwrap_or(f64::NEG_INFINITY)).collect();
        let shape_extent: Vec<ShapeExtent> = shapes.iter().map(|v| ShapeExtent::of(v)).collect();
        let reach_of = |keep: &dyn Fn(ShapeExtent) -> bool| {
            shapes.iter().zip(&shape_extent).filter(|(_, e)| keep(**e)).flat_map(|(v, _)| v).fold(Aabb::UNIT, |r, b| r.union(b))
        };
        let shape_reach = reach_of(&|_| true);
        let common_shape_reach = reach_of(&|e| e != ShapeExtent::Spills);
        Tables {
            shapes,
            top,
            oversized,
            shape_reach,
            common_shape_reach,
            shape_extent,
            friction: per_block(&|b| b.friction),
            speed_factor: per_block(&|b| b.speed_factor),
            jump_factor: per_block(&|b| b.jump_factor),
            fluids: FluidTables::new(d),
            bounce: per_block(&|b| b.bounce),
            inside: (0..d.states.len() as u32)
                .map(|id| {
                    let k = d.block_of(id).map_or(inside::NONE, |b| b.inside);
                    let down = k == inside::BUBBLE_COLUMN && d.state_properties(id).any(|p| p == ("drag", "true"));
                    if down { BUBBLES_DOWN } else { k }
                })
                .collect(),
            block: d.states.iter().map(|s| s.block).collect(),
            climbable: vec![false; d.blocks.len()],
            support_keep: d.blocks.iter().map(|b| if is_fence_gate(&b.name) { KEEP_GATE } else { 0 }).collect(),
            no_bounce: vec![false; d.blocks.len()],
            lily_pad: d.blocks.iter().position(|b| b.name == "minecraft:lily_pad").map_or(u16::MAX, |i| i as u16),
            suff_rule: (0..d.states.len() as u32)
                .map(|id| {
                    let full = d
                        .shape(d.states[id as usize].collision)
                        .iter()
                        .map(|b| (b.min, b.max))
                        .eq([([0.0; 3], [1.0; 3])]);
                    let extended = d.state_properties(id).any(|p| p == ("extended", "true"));
                    d.block_of(id).map_or(SUFF_NEVER, |b| suff_rule(&b.name, extended, full))
                })
                .collect(),
            suffocating: vec![false; d.states.len()],
            air: d
                .blocks
                .iter()
                .map(|b| matches!(b.name.as_str(), "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"))
                .collect(),
            special: Special::new(d),
            piston: piston::PistonStates::new(d),
        }
        .with_untagged_suffocation()
    }

    /// Suffocation without received tags: only the fixed rules count.
    fn with_untagged_suffocation(mut self) -> Self {
        self.suffocating = self.suff_rule.iter().map(|&r| r == SUFF_ALWAYS).collect();
        self
    }

    /// The state is air (without a table: state 0 only).
    pub fn is_air(&self, s: u32) -> bool {
        match self.block.get(s as usize) {
            Some(&b) if !self.air.is_empty() => self.air.get(b as usize).copied().unwrap_or(false),
            _ => s == 0,
        }
    }

    /// The state suffocates.
    pub fn suffocating(&self, s: u32) -> bool {
        self.suffocating.get(s as usize).copied().unwrap_or(false)
    }

    fn lily_pad(&self, s: u32) -> bool {
        self.block.get(s as usize).is_some_and(|&b| b == self.lily_pad)
    }

    /// Applies the received block tags (network identifiers = block indices).
    pub fn set_block_tags(&mut self, tags: &[(String, Vec<i32>)]) {
        let get = |name: &str| tags.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice()).unwrap_or(&[]);
        self.climbable.iter_mut().for_each(|c| *c = false);
        // The fence gate bit comes from the block itself: a reload of the tags keeps it.
        self.support_keep.iter_mut().for_each(|c| *c &= KEEP_GATE);
        self.no_bounce.iter_mut().for_each(|c| *c = false);
        self.special.glide_through.iter_mut().for_each(|c| *c = false);
        self.fluids.set_block_tags(tags);
        for (tag, set) in [
            ("minecraft:climbable", &mut self.climbable),
            ("minecraft:suppresses_bounce", &mut self.no_bounce),
            ("minecraft:can_glide_through", &mut self.special.glide_through),
        ] {
            for &b in get(tag) {
                if let Some(c) = set.get_mut(b as usize) {
                    *c = true;
                }
            }
        }
        let mut causes = vec![false; self.climbable.len()];
        for &b in get("minecraft:causes_suffocation") {
            if let Some(c) = causes.get_mut(b as usize) {
                *c = true;
            }
        }
        for (i, s) in self.suffocating.iter_mut().enumerate() {
            *s = match self.suff_rule[i] {
                SUFF_ALWAYS => true,
                SUFF_TAG => causes.get(self.block[i] as usize).copied().unwrap_or(false),
                _ => false,
            };
        }
        // Fence (kept if offset ≤ 0.5) and wall (always kept) follow their tag; the
        // fence gate is recognised by its block kind (`KEEP_GATE`), not by the tag.
        for (tag, v) in [("minecraft:fences", KEEP_FENCE), ("minecraft:walls", KEEP_WALL)] {
            for &b in get(tag) {
                if let Some(c) = self.support_keep.get_mut(b as usize) {
                    *c |= v;
                }
            }
        }
    }

    /// Local collision boxes of the state into `out`; true if the shape overflows the cube.
    pub fn collision(&self, state: u32, out: &mut Vec<Aabb>) -> bool {
        let i = state as usize;
        if let Some(s) = self.shapes.get(i) {
            out.extend_from_slice(s);
        }
        self.oversized.get(i).copied().unwrap_or(false)
    }

    /// Local box holding every collision box of every state (and the unit cube): −0.25 to 1.25
    /// sideways and 1.5 high in 26.3. The collision walk skips the cells out of its reach.
    pub fn shape_reach(&self) -> Aabb {
        self.shape_reach
    }

    /// The same for the states that stay in their cell sideways and below (all but piston heads
    /// and pitcher crops): the unit cube up to 1.5 high (fences, walls). Without such a state
    /// around, the walk needs neither the side margins nor the top one.
    pub fn common_shape_reach(&self) -> Aabb {
        self.common_shape_reach
    }

    /// Extent of the collision shape of the state (`Spills` when unknown: never too narrow).
    pub fn shape_extent(&self, state: u32) -> ShapeExtent {
        self.shape_extent.get(state as usize).copied().unwrap_or(ShapeExtent::Spills)
    }

    /// Reach of the shapes held by some sections, from what their palettes answer: `may_hold(pred)`
    /// tells whether one of the sections may hold a state satisfying `pred` (`Container::may_contain`).
    /// No block is read; nothing at all ([`Aabb::NOTHING`]) when no state there has a shape.
    pub fn reach_from_palettes(&self, may_hold: impl Fn(&dyn Fn(u32) -> bool) -> bool) -> Aabb {
        if may_hold(&|s| self.shape_extent(s) == ShapeExtent::Spills) {
            self.shape_reach
        } else if may_hold(&|s| self.shape_extent(s) != ShapeExtent::Empty) {
            self.common_shape_reach
        } else {
            Aabb::NOTHING
        }
    }

    /// Local collision boxes of the state, borrowed (empty for an unknown state).
    pub fn shape(&self, state: u32) -> &[Aabb] {
        self.shapes.get(state as usize).map_or(&[], Vec::as_slice)
    }

    /// Top of the collision shape of the state (`None` if it is empty), walked over the shape.
    pub fn collision_top(&self, state: u32) -> Option<f64> {
        top_of(self.shape(state))
    }

    /// Like `collision_top`, read from the precomputed table (falls back to the shape if the table is missing).
    pub fn collision_top_table(&self, state: u32) -> Option<f64> {
        match self.top.get(state as usize) {
            Some(&y) => (y != f64::NEG_INFINITY).then_some(y),
            None => self.collision_top(state),
        }
    }

    pub fn climbable(&self, s: u32) -> bool {
        self.block.get(s as usize).is_some_and(|&b| self.climbable[b as usize])
    }

    /// The supporting block of state `s` stays the block under the feet at offset `h` (§ 4.2):
    /// a wall or a fence gate always, a fence up to half a block.
    pub fn keeps_support(&self, s: u32, h: f32) -> bool {
        let keep = self.block.get(s as usize).map_or(0, |&b| self.support_keep[b as usize]);
        keep & (KEEP_WALL | KEEP_GATE) != 0 || (keep & KEEP_FENCE != 0 && h <= 0.5)
    }

    /// Speed factor read only on the occupied block (water block or bubble column,
    /// not a merely flooded block): never on the block below.
    pub fn speed_factor_here_only(&self, s: u32) -> bool {
        self.special.of(s) & 0x0F == SP_WATER || self.inside(s) & 0x7F == inside::BUBBLE_COLUMN
    }

    /// The occupied block is a scaffolding.
    pub fn is_scaffolding(&self, s: u32) -> bool {
        self.special.of(s) & 0x0F == SP_SCAFFOLDING
    }

    /// The state is powder snow (a flag per state: no block name compared).
    pub fn is_powder_snow(&self, s: u32) -> bool {
        self.special.of(s) & 0x0F == SP_POWDER_SNOW
    }

    /// End portal or gateway: a player's fast fall through one is forgotten.
    pub fn is_end_portal(&self, s: u32) -> bool {
        self.special.of(s) & 0x0F == SP_END_PORTAL
    }

    /// The state is a lava source (the lava block at level 0).
    pub fn is_lava_source(&self, s: u32) -> bool {
        self.fluids.fluid(s) == Fluid::Lava && self.fluids.source.get(s as usize).copied().unwrap_or(false)
    }

    /// Open trapdoor placed on a ladder of the same orientation (`below`): climbable.
    fn trapdoor_ladder(&self, s: u32, below: u32) -> bool {
        let (k, b) = (self.special.of(s), self.special.of(below));
        k & 0x0F == SP_TRAPDOOR && k & SP_FLAG != 0 && b & 0x0F == SP_LADDER && k >> 6 == b >> 6
    }

    /// An entity whose feet are in the state `s` climbs: a block of the `climbable` tag, or an open
    /// trapdoor on a ladder of the same orientation (`below`: the state under it, read only then).
    pub fn climbed(&self, s: u32, below: impl FnOnce() -> u32) -> bool {
        self.climbable(s) || (self.special.of(s) & 0x0F == SP_TRAPDOOR && self.trapdoor_ladder(s, below()))
    }

    /// The state's reaction to a fall of `dist` blocks onto it. `no_bounce`: the entity cancels
    /// the bounce (sneaking player). The factor is a 32-bit float, like the game's.
    pub fn fall_rule(&self, s: u32, dist: f64, no_bounce: bool) -> FallRule {
        const FALL: &str = "minecraft:fall";
        match self.special.fall.get(s as usize).copied().unwrap_or(FALL_ORDINARY) {
            FALL_SNOW => FallRule::Snow,
            FALL_SLIME if no_bounce => FallRule::Nothing,
            FALL_SLIME => FallRule::Damage(dist, 0.0, FALL),
            FALL_FIFTH => FallRule::Damage(dist, f64::from(0.2f32), FALL),
            FALL_HALF => FallRule::Damage(dist * 0.5, 1.0, FALL),
            FALL_TIP => FallRule::Damage(dist + 2.5, 2.0, "minecraft:stalagmite"),
            _ => FallRule::Damage(dist, 1.0, FALL),
        }
    }

    /// The state can be glided through (tag `can_glide_through`): climbable, but a gliding entity
    /// does not climb it.
    pub fn glide_through(&self, s: u32) -> bool {
        self.block
            .get(s as usize)
            .is_some_and(|&b| self.special.glide_through.get(b as usize).copied().unwrap_or(false))
    }

    /// Landing with state `s` under the feet never bounces (carpets and the like on a bouncy block).
    pub fn suppresses_bounce(&self, s: u32) -> bool {
        self.block.get(s as usize).is_some_and(|&b| self.no_bounce[b as usize])
    }

    /// Walking on state `s` holds back (slime block).
    pub fn is_slime(&self, s: u32) -> bool {
        self.inside(s) == inside::SLIME
    }

    /// State `s` is a bubble column, going up or down.
    pub fn is_bubble_column(&self, s: u32) -> bool {
        self.inside(s) & 0x7F == inside::BUBBLE_COLUMN
    }

    fn inside(&self, s: u32) -> u8 {
        self.inside.get(s as usize).copied().unwrap_or(inside::NONE)
    }

    /// The state is a honey block.
    pub fn is_honey(&self, s: u32) -> bool {
        self.inside(s) == inside::HONEY
    }
}

// ---------- Attributes ----------

#[derive(Debug, Clone, Default)]
struct Attr {
    base: f64,
    /// (identifier, amount, operation 0/1/2)
    modifiers: Vec<(String, f64, i32)>,
}

impl Attr {
    fn value(&self) -> f64 {
        let mut base = self.base;
        for m in self.modifiers.iter().filter(|m| m.2 == 0) {
            base += m.1;
        }
        let mut r = base;
        for m in self.modifiers.iter().filter(|m| m.2 == 1) {
            r += base * m.1;
        }
        for m in self.modifiers.iter().filter(|m| m.2 == 2) {
            r *= 1.0 + m.1;
        }
        r
    }
}

fn l2(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Sprint modifier: same identifier as the server's, so that a received attribute
/// replaces it instead of adding to it.
const SPRINT_MODIFIER: &str = "minecraft:sprinting";

/// Base values of the player's attributes (replaced by those received from the server).
/// Range of values of an attribute (min, max); `None` for an unbounded or unknown attribute.
fn attribute_range(name: &str) -> Option<(f64, f64)> {
    Some(match name {
        "minecraft:movement_speed" | "minecraft:flying_speed" => (0.0, 1024.0),
        "minecraft:jump_strength" => (0.0, 32.0),
        "minecraft:step_height" => (0.0, 10.0),
        "minecraft:gravity" => (-1.0, 1.0),
        "minecraft:sneaking_speed" | "minecraft:movement_efficiency" | "minecraft:water_movement_efficiency" => {
            (0.0, 1.0)
        }
        "minecraft:bounciness" => (0.0, 1.0),
        "minecraft:friction_modifier" | "minecraft:air_drag_modifier" => (0.0, 2048.0),
        "minecraft:scale" => (0.0625, 16.0),
        "minecraft:safe_fall_distance" | "minecraft:luck" => (-1024.0, 1024.0),
        "minecraft:fall_damage_multiplier" => (0.0, 100.0),
        "minecraft:max_health" => (1.0, 1024.0),
        "minecraft:max_absorption" => (0.0, 2048.0),
        "minecraft:name_tag_distance" | "minecraft:below_name_distance" => (0.0, 512.0),
        _ => return None,
    })
}

/// Final value of an attribute brought back into its range; a NaN gives the minimum.
pub fn sanitize_attribute(name: &str, v: f64) -> f64 {
    match attribute_range(name) {
        Some((lo, hi)) => {
            if v.is_nan() {
                lo
            } else {
                v.clamp(lo, hi)
            }
        }
        None => v,
    }
}

const DEFAULTS: [(&str, f64); 13] = [
    ("minecraft:movement_speed", 0.1),
    ("minecraft:jump_strength", 0.42),
    ("minecraft:step_height", 0.6),
    ("minecraft:gravity", 0.08),
    ("minecraft:sneaking_speed", 0.3),
    ("minecraft:friction_modifier", 1.0),
    ("minecraft:air_drag_modifier", 1.0),
    ("minecraft:movement_efficiency", 0.0),
    ("minecraft:water_movement_efficiency", 0.0),
    ("minecraft:bounciness", 0.0),
    ("minecraft:scale", 1.0),
    ("minecraft:safe_fall_distance", 3.0),
    ("minecraft:fall_damage_multiplier", 1.0),
];

/// Whole damage of a fall of `dist` blocks (after the block's rule) with the factor `mult`, for an
/// entity's safe distance and damage multiplier; 0 or less: unharmed.
fn fall_damage(dist: f64, mult: f64, safe: f64, multiplier: f64) -> f64 {
    ((dist + 1.0e-6 - safe) * mult * multiplier).floor()
}

// ---------- Tools common to entities ----------

fn state_of(w: &dyn World, p: [i32; 3]) -> u32 {
    w.state(p[0], p[1], p[2]).unwrap_or(0)
}

/// Fluids touched by the box `b` (shrunk by 0.001) of an entity with feet `pos`: heights
/// of water and lava above the feet, eyes (`eye_y`) in water; adds the push of the
/// currents to `vel` if `pushed` (§ 8.1). Player rule: average current of the touched blocks.
#[allow(clippy::too_many_arguments)]
pub fn scan_fluids(
    w: &dyn World,
    t: &Tables,
    b: &Aabb,
    pos: [f64; 3],
    eye_y: f64,
    pushed: bool,
    fast_lava: bool,
    vel: &mut [f64; 3],
) -> (f64, f64, bool) {
    scan_fluids_rule(w, t, b, pos, eye_y, pushed, fast_lava, vel, true)
}

/// Like `scan_fluids` for an entity other than a player (items, orbs, projectiles,
/// vehicles, mobs): the sum of the currents is brought to a length of 1 instead of being
/// averaged.
#[allow(clippy::too_many_arguments)]
pub fn scan_fluids_entity(
    w: &dyn World,
    t: &Tables,
    b: &Aabb,
    pos: [f64; 3],
    eye_y: f64,
    pushed: bool,
    fast_lava: bool,
    vel: &mut [f64; 3],
) -> (f64, f64, bool) {
    scan_fluids_rule(w, t, b, pos, eye_y, pushed, fast_lava, vel, false)
}

#[allow(clippy::too_many_arguments)]
fn scan_fluids_rule(
    w: &dyn World,
    t: &Tables,
    b: &Aabb,
    pos: [f64; 3],
    eye_y: f64,
    pushed: bool,
    fast_lava: bool,
    vel: &mut [f64; 3],
    player: bool,
) -> (f64, f64, bool) {
    let b = b.deflate(0.001);
    let lo = b.min.map(|v| v.floor() as i32);
    let hi = b.max.map(|v| v.ceil() as i32 - 1);
    let (mut water, mut lava) = (0.0f64, 0.0f64);
    let (ex, ez) = (pos[0].floor() as i32, pos[2].floor() as i32);
    let mut eyes = false;
    // Current of each fluid, its sources apart from its running part: sum of the flows, count,
    // greatest height seen so far.
    let mut current = [([0.0f64; 3], 0u32, 0.0f64); 4];
    let st = |x: i32, y: i32, z: i32| state_of(w, [x, y, z]);
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let s = st(x, y, z);
                let f = t.fluids.fluid(s);
                if f == Fluid::None {
                    continue;
                }
                let h = if t.fluids.fluid(st(x, y + 1, z)) == f { 1.0 } else { f64::from(t.fluids.height[s as usize]) };
                let top = f64::from(y) + h;
                if top < b.min[1] {
                    continue;
                }
                let depth = top - pos[1];
                let (level, i) = match f {
                    Fluid::Water => (&mut water, 0),
                    _ => (&mut lava, 2),
                };
                *level = level.max(depth);
                // Eye in water: height seen by the camera (source under a sturdy ceiling = 1).
                if f == Fluid::Water
                    && x == ex
                    && z == ez
                    && eye_y >= f64::from(y)
                    && eye_y <= f64::from(y) + f64::from(t.fluids.camera_height(s, st(x, y + 1, z)))
                {
                    eyes = true;
                }
                if pushed {
                    let running = !t.fluids.source.get(s as usize).copied().unwrap_or(false);
                    let c = &mut current[i + usize::from(running)];
                    c.2 = c.2.max(depth);
                    let mut flow = t.fluids.flow(&st, f, x, y, z);
                    if c.2 < 0.4 {
                        flow = flow.map(|v| v * c.2);
                    }
                    for (a, v) in c.0.iter_mut().zip(flow) {
                        *a += v;
                    }
                    c.1 += 1;
                }
            }
        }
    }
    if pushed {
        let lava_scale = if fast_lava { 0.007 } else { 0.002_333_333_333_333_333_5 };
        // One push a tick, all the currents together.
        let mut push = [0.0f64; 3];
        for ((sum, n, _), scale) in current.into_iter().zip([0.014, 0.014, lava_scale, lava_scale]) {
            if n == 0 || l2(sum) < f64::from(1.0e-5f32) {
                continue;
            }
            let (mean, length) = (1.0 / f64::from(n), l2(sum).sqrt());
            for (p, v) in push.iter_mut().zip(sum) {
                *p += if player { v * mean } else { v / length } * scale;
            }
        }
        // The least push that gets a body at rest moving.
        const MIN: f64 = 0.004_500_000_000_000_000_5;
        let (x, z, l) = (vel[0] + push[0], vel[2] + push[2], l2(push).sqrt());
        if x * x + z * z < 9.0e-6 && l > f64::from(1.0e-5f32) && l < MIN {
            push = push.map(|v| v / l * MIN);
        }
        for (v, d) in vel.iter_mut().zip(push) {
            *v += d;
        }
    }
    (water, lava, eyes)
}

/// Any fluid in a cell the box `b` overlaps.
fn box_has_fluid(w: &dyn World, t: &Tables, b: &Aabb) -> bool {
    let lo = b.min.map(|v| v.floor() as i32);
    let hi = b.max.map(|v| v.ceil() as i32 - 1);
    (lo[1]..=hi[1]).any(|y| {
        (lo[2]..=hi[2])
            .any(|z| (lo[0]..=hi[0]).any(|x| t.fluids.fluid(state_of(w, [x, y, z])) != Fluid::None))
    })
}

/// Velocity of a gliding tick from `v` for a look (`yaw`, `pitch`, degrees) and an effective
/// gravity: lift according to the pitch, fall turned into speed, drag 0.99/0.98/0.99.
pub fn glide_velocity(mut v: [f64; 3], yaw: f32, pitch: f32, gravity: f64) -> [f64; 3] {
    let look = view_vector(pitch, yaw);
    let lean = pitch * DEG;
    let look_hor = (look[0] * look[0] + look[2] * look[2]).sqrt();
    let move_hor = (v[0] * v[0] + v[2] * v[2]).sqrt();
    let lift = f64::from(lean).cos().powi(2);
    v[1] += gravity * (-1.0 + lift * 0.75);
    if v[1] < 0.0 && look_hor > 0.0 {
        let c = v[1] * -0.1 * lift;
        v[0] += look[0] * c / look_hor;
        v[1] += c;
        v[2] += look[2] * c / look_hor;
    }
    if lean < 0.0 && look_hor > 0.0 {
        let c = move_hor * f64::from(-sin_t(lean)) * 0.04;
        v[0] += -look[0] * c / look_hor;
        v[1] += c * 3.2;
        v[2] += -look[2] * c / look_hor;
    }
    if look_hor > 0.0 {
        v[0] += (look[0] / look_hor * move_hor - v[0]) * 0.1;
        v[2] += (look[2] / look_hor * move_hor - v[2]) * 0.1;
    }
    [v[0] * f64::from(0.99f32), v[1] * f64::from(0.98f32), v[2] * f64::from(0.99f32)]
}

/// Main supporting block of an entity on the ground with box `b` and feet `pos` (§ 6.5, without the
/// second offset search).
pub fn support_of(w: &dyn World, b: &Aabb, pos: [f64; 3]) -> Option<[i32; 3]> {
    support_of_with(w, b, pos, collide::WalkPath::current())
}

/// `support_of` on a given path of the collision walk.
pub(crate) fn support_of_with(w: &dyn World, b: &Aabb, pos: [f64; 3], path: collide::WalkPath) -> Option<[i32; 3]> {
    let zone = support_zone(b);
    let mut best: Option<([i32; 3], f64)> = None;
    // Same cells as the collisions (one-block margin, corners ignored, edges reserved for shapes
    // that overflow): standing on a fence or a wall (1.5 blocks), the support is under the
    // row of the feet.
    collide::with_cell(collide::IsFreePath::current(), |cell| {
        collide::walk_checked(w, &zone, collide::WalkOrder::YOuter, path, cell, |at, _| {
            keep_closer_support(&mut best, at, pos);
            false
        })
    });
    best.map(|b| b.0)
}

/// `support_of` for the box `b` a movement made by [`collide::resolve_keeping`] just reached
/// (`kept`: what it kept): the same answer, taken from the kept boxes without walking the cells
/// again when they can tell it (`CollectedBlocks::support_cells`), otherwise by the walk.
pub fn support_of_kept(w: &dyn World, kept: &collide::CollectedBlocks, b: &Aabb, pos: [f64; 3]) -> Option<[i32; 3]> {
    let Some(cells) = kept.support_cells(support_zone(b)) else { return support_of(w, b, pos) };
    let mut best: Option<([i32; 3], f64)> = None;
    for at in cells {
        keep_closer_support(&mut best, at, pos);
    }
    best.map(|b| b.0)
}

impl collide::CollectedBlocks {
    /// The kept boxes can answer the support search of box `b` without a walk (measurement).
    pub fn answers_support_of(&self, b: &Aabb) -> bool {
        self.support_cells(support_zone(b)).is_some()
    }
}

/// Thin slab under the feet of box `b` where the supporting block is searched.
fn support_zone(b: &Aabb) -> Aabb {
    Aabb { min: [b.min[0], b.min[1] - 1.0e-6, b.min[2]], max: [b.max[0], b.min[1], b.max[2]] }
}

/// Keeps in `best` the cell `at` if its centre is closer to the feet `pos` than the best so far;
/// at equal distance the greatest (y, z, x) wins, so the result does not depend on the order the
/// cells come in.
fn keep_closer_support(best: &mut Option<([i32; 3], f64)>, at: [i32; 3], pos: [f64; 3]) {
    let [x, y, z] = at;
    let c = [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5];
    let d2 = (0..3).map(|a| (c[a] - pos[a]).powi(2)).sum::<f64>();
    let better = match *best {
        None => true,
        Some((p, bd)) => d2 < bd || (d2 == bd && (y, z, x) > (p[1], p[2], p[0])),
    };
    if better {
        *best = Some((at, d2));
    }
}

/// Position under the feet `pos` with an offset `h`, according to the supporting block (§ 4.2).
pub fn below_of(support: Option<[i32; 3]>, pos: [f64; 3], t: &Tables, w: &dyn World, h: f32) -> [i32; 3] {
    let y = (pos[1] - f64::from(h)).floor() as i32;
    if let Some(s) = support {
        if h <= 1.0e-5 {
            return s;
        }
        if w.state(s[0], s[1], s[2]).is_some_and(|st| t.keeps_support(st, h)) {
            return s;
        }
        return [s[0], y, s[2]];
    }
    [pos[0].floor() as i32, y, pos[2].floor() as i32]
}

// ---------- Player ----------

/// What moves the player: their own movement, a piston (slowdown not applied), or another
/// entity (opening shulker: slowdown applied, no caution at the edge).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveBy {
    Own,
    Piston,
    Other,
}

/// Keys of the tick (in the order of the input packet).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Input {
    pub forward: bool,
    pub backward: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub shift: bool,
    pub sprint: bool,
}

impl Input {
    pub fn bits(&self) -> u8 {
        [self.forward, self.backward, self.left, self.right, self.jump, self.shift, self.sprint]
            .iter()
            .enumerate()
            .fold(0, |acc, (i, &b)| acc | (u8::from(b) << i))
    }
}

/// Status effects of the local player that touch movement (`movement.md` § 2.3, 4.3, 4.5, 4.6, 8.4);
/// an effect is active from its addition by the server until its removal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MoveEffects {
    /// Jump boost: amplifier.
    pub jump_boost: Option<i32>,
    /// Levitation: amplifier.
    pub levitation: Option<i32>,
    pub slow_falling: bool,
    pub dolphins_grace: bool,
    /// Blindness: restricted mobility (no sprint).
    pub blindness: bool,
    /// Weaving: lesser slowdown in the cobweb.
    pub weaving: bool,
}

impl MoveEffects {
    /// Effect added (`Some(amplifier)`) or removed (`None`), by registry name.
    pub fn set(&mut self, name: &str, amplifier: Option<i32>) {
        match name {
            "minecraft:jump_boost" => self.jump_boost = amplifier,
            "minecraft:levitation" => self.levitation = amplifier,
            "minecraft:slow_falling" => self.slow_falling = amplifier.is_some(),
            "minecraft:dolphins_grace" => self.dolphins_grace = amplifier.is_some(),
            "minecraft:blindness" => self.blindness = amplifier.is_some(),
            "minecraft:weaving" => self.weaving = amplifier.is_some(),
            _ => {}
        }
    }
}

/// Posture of the player, which sets its box and its eyes (`movement.md` § 6.1). `Swimming` is also used
/// for crawling out of the water.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pose {
    #[default]
    Standing,
    Crouching,
    Swimming,
    /// Elytra gliding (0.6 × 0.6, eyes at 0.4).
    FallFlying,
    /// Spin attack of the Riptide trident (0.6 × 0.6, eyes at 0.4).
    SpinAttack,
}

/// How a neighbouring entity pushes the local player at its own tick (client side, only the
/// local player is pushed by the others).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pusher {
    /// Does not push (item, bat, armor stand, parrot, team rule…).
    #[default]
    None,
    /// Alive: pushes when the boxes overlap.
    Living,
    /// Boat: box inflated by 0.2 (−0.01 in height), if the player's feet are not higher
    /// than the bottom of the boat.
    Boat,
}

/// Entity near the local player, supplied by the application before each tick (push,
/// spin attack).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nearby {
    pub bb: Aabb,
    pub pos: [f64; 3],
    /// Alive (stops a spin attack that touches it).
    pub living: bool,
    pub pusher: Pusher,
}

/// What the tick asks to send to the server, and what the client reacts to by itself.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Signals {
    /// Block walked on this tick, on the ground and without sneaking: the game runs that block's
    /// step effect on the client too (a redstone ore gives off its dust and lights up).
    pub stepped_on: Option<[i32; 3]>,
    /// New sprint state (player command).
    pub sprinting: Option<bool>,
    /// New flight state (abilities packet).
    pub flying: Option<bool>,
    /// Jump forced by auto-jump this tick (to include in the input packet).
    pub auto_jump: bool,
    /// Glide started this tick (player command `START_FALL_FLYING`).
    pub start_fall_flying: bool,
    /// Block 0.2 under the feet the player landed on after a fall, and the fall distance (this
    /// tick or a push since the last one): the game runs that block's fall effect on the client
    /// too (honey plays its slide sound, powder snow a fall sound).
    pub landed_on: Option<([i32; 3], f64)>,
    /// Slides along a honey block's side (one per honey block): each may play its sound.
    pub honey_slides: u8,
}

#[derive(Debug, Clone)]
pub struct Player {
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
    pub minor_collision: bool,
    pub flying: bool,
    pub may_fly: bool,
    /// Spectator mode: forced flight, no collision or block effect, never on the ground (§ 2.1, 6.2).
    pub spectator: bool,
    pub fly_speed: f32,
    pub sprinting: bool,
    /// Sprint state the server was last told by this client ([`Player::sprint_news`]).
    sprint_told: bool,
    /// Sneaking in the sense of inputs (slowdown, caution at the edge).
    pub crouching: bool,
    /// Swimming (state), distinct from the posture.
    pub swimming: bool,
    /// Posture: box and eye height, updated at the end of the tick.
    pub pose: Pose,
    /// Status effects that touch movement.
    pub effects: MoveEffects,
    pub fall_distance: f64,
    pub water_height: f64,
    pub lava_height: f64,
    pub eyes_in_water: bool,
    /// The player can eat (food > 6); received from the server, true while waiting.
    pub food_ok: bool,
    /// Fast-lava dimension (environment attribute, the Nether by default).
    pub fast_lava: bool,
    /// Item being used (except as a passenger): speed multiplier and sprint allowed
    /// by its use effects (§ 2.3, 2.4).
    pub using_item: Option<(f32, bool)>,
    /// Auto-jump (`autoJump` setting).
    pub auto_jump: bool,
    /// Forward double-tap window to sprint, in ticks (`sprintWindow` setting, 7).
    pub sprint_window: u32,
    /// Gliding (shared entity flag 7): set here at the start, then as the server
    /// sends it back in the entity data.
    pub fall_flying: bool,
    /// A usable glider item is worn in place (elytra not about to break).
    pub glider: bool,
    /// Leather boots on the feet: walks on powder snow and climbs.
    pub leather_boots: bool,
    /// Spin attack (Riptide): ticks remaining, and entity flag (posture).
    pub spin_attack_ticks: u32,
    pub spin_attack: bool,
    /// Neighbouring entities of the tick (filled by the application).
    pub nearby: Vec<Nearby>,
    /// Firework rockets hooked to the player this tick (push while gliding).
    pub rocket_boosts: u32,
    /// In powder snow during the tick, and at the previous tick.
    in_powder_snow: bool,
    was_in_powder_snow: bool,
    /// Shift held this tick ("goes down" for collision shapes).
    descending: bool,
    jump_delay: u32,
    fly_toggle: u32,
    sprint_tap: u32,
    auto_jump_time: u32,
    /// Normalised key vector (sideways, forward) of the tick.
    move_vec: (f32, f32),
    prev_jump: bool,
    prev_shift: bool,
    prev_forward: bool,
    support: Option<[i32; 3]>,
    attrs: HashMap<String, Attr>,
    /// Blocking multiplier (cobweb, berries…) applied to the next movement.
    stuck: [f64; 3],
    /// Piston pushes accumulated during the tick (cap per axis).
    piston_deltas: piston::PistonDeltas,
    /// Position at the start of the tick.
    old_pos: [f64; 3],
    /// Movements of the tick: (start, end, requested movement).
    moves: Vec<([f64; 3], [f64; 3], [f64; 3])>,
    /// Buffers kept from one tick to the next: cells already crossed by the block effects, boxes
    /// in front for the auto-jump.
    seen: Vec<[i32; 3]>,
    /// Its movements went through water since the last base tick (the fall is forgotten).
    crossed_water: bool,
    boxes: Vec<Aabb>,
    /// Block landed on after a fall since the last tick's report ([`Signals::landed_on`]).
    landed_on: Option<([i32; 3], f64)>,
    /// Simulated by a server that receives its positions ([`Player::server_tick`]): a movement without
    /// any vertical part says nothing of the ground.
    server_side: bool,
    /// Slides along a honey block's side since the last tick's report ([`Signals::honey_slides`]).
    honey_slides: u8,
    /// Bounced off a block since the flag was last taken: a server tells the others where.
    pub bounced: bool,
}

impl Player {
    pub fn new(pos: [f64; 3], yaw: f32, pitch: f32) -> Self {
        Player {
            pos,
            vel: [0.0; 3],
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            vertical_collision: false,
            minor_collision: false,
            flying: false,
            may_fly: false,
            spectator: false,
            fly_speed: 0.05,
            sprinting: false,
            sprint_told: false,
            crouching: false,
            swimming: false,
            pose: Pose::Standing,
            effects: MoveEffects::default(),
            fall_distance: 0.0,
            water_height: 0.0,
            lava_height: 0.0,
            eyes_in_water: false,
            food_ok: true,
            fast_lava: false,
            using_item: None,
            auto_jump: false,
            sprint_window: 7,
            fall_flying: false,
            glider: false,
            leather_boots: false,
            spin_attack_ticks: 0,
            spin_attack: false,
            nearby: Vec::new(),
            rocket_boosts: 0,
            in_powder_snow: false,
            was_in_powder_snow: false,
            descending: false,
            jump_delay: 0,
            fly_toggle: 0,
            sprint_tap: 0,
            auto_jump_time: 0,
            move_vec: (0.0, 0.0),
            prev_jump: false,
            prev_shift: false,
            prev_forward: false,
            support: None,
            stuck: [0.0; 3],
            piston_deltas: Default::default(),
            old_pos: pos,
            moves: Vec::new(),
            seen: Vec::new(),
            crossed_water: false,
            boxes: Vec::new(),
            landed_on: None,
            server_side: false,
            honey_slides: 0,
            bounced: false,
            attrs: DEFAULTS.iter().map(|&(n, v)| (n.to_owned(), Attr { base: v, modifiers: Vec::new() })).collect(),
        }
    }

    /// Velocity imposed by the server (entity movement packet: knockback from hits,
    /// arrows, wind charges…): replaces the velocity as is.
    pub fn set_motion(&mut self, v: [f64; 3]) {
        self.vel = v;
    }

    /// Explosion knockback (`protocol-supplements.md` § 3): added as is to the velocity, if
    /// its three components are finite; the next tick does the rest.
    pub fn push(&mut self, v: [f64; 3]) -> bool {
        if !v.iter().all(|c| c.is_finite()) {
            return false;
        }
        for (a, b) in self.vel.iter_mut().zip(v) {
            *a += b;
        }
        true
    }

    /// Attribute received from the server: base and modifiers replaced in full (the local sprint
    /// included, like the game; the server sends back its own under the same identifier). A
    /// duplicated identifier counts only once (the last received).
    pub fn set_attribute(&mut self, name: &str, base: f64, modifiers: Vec<(String, f64, i32)>) {
        let a = self.attrs.entry(name.to_owned()).or_default();
        a.base = base;
        a.modifiers.clear();
        for m in modifiers {
            a.modifiers.retain(|o| o.0 != m.0);
            a.modifiers.push(m);
        }
    }

    /// Value of an attribute received from the server, if it sent it.
    pub fn attribute(&self, name: &str) -> Option<f64> {
        self.attrs.get(name).map(|a| sanitize_attribute(name, a.value()))
    }

    fn attr(&self, name: &str) -> f64 {
        self.attrs.get(name).map_or(0.0, |a| sanitize_attribute(name, a.value()))
    }

    /// Damage the player expects from a fall of `dist` blocks (factor `mult`), which its fall
    /// sounds follow; none for one who may fly.
    pub fn fall_damage(&self, dist: f64, mult: f64) -> f64 {
        if self.may_fly {
            return 0.0;
        }
        let safe = self.attr("minecraft:safe_fall_distance");
        fall_damage(dist, mult, safe, self.attr("minecraft:fall_damage_multiplier")).max(0.0)
    }

    /// The player's client dropped its entity for a new one: the attributes keep their base and
    /// lose their modifiers (`keep` bit 0: kept too), the sprint, the gliding, the postures and
    /// the powder snow start afresh (bit 1: kept).
    pub fn respawn(&mut self, keep: u8) {
        if keep & 1 == 0 {
            for a in self.attrs.values_mut() {
                a.modifiers.clear();
            }
        }
        if keep & 2 == 0 {
            self.sprinting = false;
            self.sprint_told = false;
            self.reset_entity_state();
        }
    }

    /// Sprint state the server has to be told: the one that differs from the last it was told by
    /// this client. A sprint the server ended (a sprinting hit) and the key started again before
    /// then is no news, like in the game: the server still counts the player as not sprinting.
    pub fn sprint_news(&mut self) -> Option<bool> {
        let news = self.sprinting != self.sprint_told;
        self.sprint_told = self.sprinting;
        news.then_some(self.sprinting)
    }

    /// Starts or ends the sprint, its speed modifier with it.
    pub fn sprint(&mut self, on: bool) {
        self.sprinting = on;
        let a = self.attrs.entry("minecraft:movement_speed".into()).or_default();
        a.modifiers.retain(|m| m.0 != SPRINT_MODIFIER);
        if on {
            a.modifiers.push((SPRINT_MODIFIER.into(), f64::from(0.3f32), 2));
        }
    }

    fn scale(&self) -> f64 {
        self.attr("minecraft:scale")
    }

    /// Dimensions (width, height) of the current posture.
    pub fn dimensions(&self) -> (f64, f64) {
        self.dimensions_of(self.pose)
    }

    /// Width, height and eyes of the posture at scale 1, in `f32` like the game.
    fn base_dimensions(pose: Pose) -> (f32, f32, f32) {
        match pose {
            Pose::Swimming | Pose::FallFlying | Pose::SpinAttack => (0.6, 0.6, 0.4),
            Pose::Crouching => (0.6, 1.5, 1.27),
            Pose::Standing => (0.6, 1.8, 1.62),
        }
    }

    /// (width, height): products in `f32` (dimensions × scale), like the game's box.
    fn dimensions_of(&self, pose: Pose) -> (f64, f64) {
        let s = self.scale() as f32;
        let (w, h, _) = Self::base_dimensions(pose);
        let (w, h) = if s == 1.0 { (w, h) } else { (w * s, h * s) };
        (f64::from(w), f64::from(h))
    }

    pub fn eye_height(&self) -> f64 {
        let s = self.scale() as f32;
        let e = Self::base_dimensions(self.pose).2;
        f64::from(if s == 1.0 { e } else { e * s })
    }

    /// The box of this posture (shrunk by 1e-7) touches no block nor solid entity.
    fn fits(&self, w: &dyn World, pose: Pose) -> bool {
        let (bw, bh) = self.dimensions_of(pose);
        is_free(w, &self.box_with(bw, bh).deflate(1.0e-7))
    }

    /// The world as seen by the player's collision searches: shapes of scaffolding and
    /// powder snow depending on its height, Shift, its fall and its boots.
    fn ctx<'a>(&self, w: &'a dyn World, t: &'a Tables) -> CtxWorld<'a> {
        CtxWorld {
            w,
            t,
            bottom: self.pos[1],
            descending: self.descending,
            fall: self.fall_distance,
            boots: self.leather_boots,
            asker: [self.pos[0], self.pos[2]],
        }
    }

    /// The same world, for whoever wants to list the collisions as the player sees them
    /// (collision shape debug tracer).
    pub fn collision_view<'a>(&self, w: &'a dyn World, t: &'a Tables) -> impl World + 'a {
        self.ctx(w, t)
    }

    /// Main supporting block (`None` in the air).
    pub fn supporting_block(&self) -> Option<[i32; 3]> {
        self.support
    }

    /// Occupied climbable block: never as a spectator nor in flight; not while gliding,
    /// in a block one glides through; an open trapdoor placed on a ladder of the same
    /// orientation counts as a ladder.
    pub fn on_climbable(&self, w: &dyn World, t: &Tables) -> bool {
        if self.spectator || self.flying {
            return false;
        }
        let p = self.block_pos();
        let s = Self::state_at(w, p);
        if self.fall_flying && t.glide_through(s) {
            return false;
        }
        t.climbed(s, || Self::state_at(w, [p[0], p[1] - 1, p[2]]))
    }

    /// End-of-tick posture: the targeted one (swimming, otherwise sneaking if Shift outside flight, otherwise standing)
    /// if it fits, or always as a spectator; otherwise sneaking if that fits; otherwise crawling.
    /// Nothing changes if even the swimming box does not fit.
    fn update_pose(&mut self, w: &dyn World, shift: bool) {
        if !self.fits(w, Pose::Swimming) {
            return;
        }
        let desired = if self.swimming {
            Pose::Swimming
        } else if self.fall_flying {
            Pose::FallFlying
        } else if self.spin_attack {
            Pose::SpinAttack
        } else if shift && !self.flying {
            Pose::Crouching
        } else {
            Pose::Standing
        };
        self.pose = if self.spectator || self.fits(w, desired) {
            desired
        } else if self.fits(w, Pose::Crouching) {
            Pose::Crouching
        } else {
            Pose::Swimming
        };
    }

    /// Passenger posture: always the targeted one (sneaking if Shift, otherwise standing).
    pub fn set_passenger_pose(&mut self, shift: bool) {
        self.pose = if shift && !self.flying { Pose::Crouching } else { Pose::Standing };
    }

    /// Crawls: swimming posture out of the water (or gliding posture without gliding, like the game).
    pub fn crawling(&self) -> bool {
        let visually_swimming = self.pose == Pose::Swimming || (!self.fall_flying && self.pose == Pose::FallFlying);
        visually_swimming && self.water_height <= 0.0
    }

    fn box_with(&self, w: f64, h: f64) -> Aabb {
        let r = w / 2.0;
        Aabb {
            min: [self.pos[0] - r, self.pos[1], self.pos[2] - r],
            max: [self.pos[0] + r, self.pos[1] + h, self.pos[2] + r],
        }
    }

    pub fn bounding_box(&self) -> Aabb {
        let (w, h) = self.dimensions();
        self.box_with(w, h)
    }

    /// Position under the feet with an offset (§ 4.2).
    fn below(&self, t: &Tables, w: &dyn World, h: f32) -> [i32; 3] {
        below_of(self.support, self.pos, t, w, h)
    }

    /// Block under the feet with an offset `h` (1e-5: support block; 0.2: effect block).
    pub fn on_pos(&self, t: &Tables, w: &dyn World, h: f32) -> [i32; 3] {
        self.below(t, w, h)
    }

    fn state_at(w: &dyn World, p: [i32; 3]) -> u32 {
        w.state(p[0], p[1], p[2]).unwrap_or(0)
    }

    fn block_pos(&self) -> [i32; 3] {
        self.pos.map(|v| v.floor() as i32)
    }

    /// One tick of the local player, in the official order. Returns the changes to report.
    pub fn tick(&mut self, input: Input, w: &dyn World, t: &Tables) -> Signals {
        let mut input = input;
        let mut sig = Signals::default();
        self.old_pos = self.pos;
        self.descending = input.shift;
        // Ticks of the other entities, replayed here: hooked rockets, pushes from neighbours.
        for _ in 0..std::mem::take(&mut self.rocket_boosts) {
            self.rocket_boost();
        }
        self.pushed_by_neighbours(w, t);
        // Powder snow: the state of the previous tick, reset (base tick).
        self.was_in_powder_snow = self.in_powder_snow;
        self.in_powder_snow = false;
        // Spectator: never on the ground (§ 2.1, step 1).
        if self.spectator {
            self.on_ground = false;
        }
        // Fluids (base tick): the eyes of the previous tick still say what is deep enough to sprint.
        let was_eyes_in_water = self.eyes_in_water;
        self.update_fluids(w, t);
        let in_water = self.water_height > 0.0;
        let under_water = self.eyes_in_water;
        // Swimming (§ 8.2).
        if self.flying {
            self.swimming = false;
        } else if self.swimming {
            self.swimming = self.sprinting && in_water;
        } else {
            let here = Self::state_at(w, self.block_pos());
            self.swimming = self.sprinting && under_water && t.fluids.fluid(here) == Fluid::Water;
        }

        // --- AI of the local player (§ 2.2) ---
        if self.sprint_tap > 0 {
            self.sprint_tap -= 1;
        }
        let (prev_jump, prev_shift, prev_forward) = (self.prev_jump, self.prev_shift, self.prev_forward);
        // Sneaking.
        self.crouching = !self.flying && !self.swimming && {
            let cw = self.ctx(w, t);
            self.fits(&cw, Pose::Crouching) && (prev_shift || !self.fits(&cw, Pose::Standing))
        };
        // Keys → normalised vector (sideways, forward).
        let fwd = f32::from(i8::from(input.forward) - i8::from(input.backward));
        let side = f32::from(i8::from(input.left) - i8::from(input.right));
        let len = (fwd * fwd + side * side).sqrt();
        let (mut sx, mut fz) = if len > 0.0 { (side / len, fwd / len) } else { (0.0, 0.0) };
        self.move_vec = (sx, fz);
        // Auto-jump decided at the previous tick's movement: forced jump (§ 2.6).
        let mut was_auto = false;
        if self.auto_jump_time > 0 {
            self.auto_jump_time -= 1;
            was_auto = true;
            input.jump = true;
            sig.auto_jump = true;
        }
        // Push out of the suffocating blocks, at the four corners (§ 2.2).
        if !self.spectator {
            let r = self.dimensions().0 * 0.35;
            let (x, z) = (self.pos[0], self.pos[2]);
            for (dx, dz) in [(-r, r), (-r, -r), (r, -r), (r, r)] {
                self.move_towards_closest_space(w, t, x + dx, z + dz);
            }
        }
        let forward_now = fz > 1.0e-5;
        let slowing_use = self.using_item.is_some_and(|u| !u.1);
        if prev_shift || input.backward || slowing_use {
            self.sprint_tap = 0;
        }
        // Sprint (§ 2.3).
        // Blindness: restricted mobility, sprint impossible.
        let sprint_possible = |p: &Player, allow_shallow: bool| {
            !p.effects.blindness && (p.food_ok || p.may_fly) && (allow_shallow || !in_water || was_eyes_in_water)
        };
        let moving_slowly = self.crouching || self.crawling();
        if !self.sprinting
            && forward_now
            && sprint_possible(self, self.flying)
            && !slowing_use
            && (!self.fall_flying || under_water)
            && (!moving_slowly || under_water)
        {
            if !prev_forward {
                if self.sprint_tap > 0 {
                    self.sprint(true);
                } else {
                    self.sprint_tap = self.sprint_window;
                }
            }
            if input.sprint {
                self.sprint(true);
            }
        }
        if self.sprinting {
            let stop = if self.swimming {
                !sprint_possible(self, true) || !in_water || (!forward_now && !self.on_ground && !input.shift)
            } else {
                !sprint_possible(self, self.flying)
                    || !forward_now
                    || (self.horizontal_collision && !self.minor_collision)
            };
            if stop {
                self.sprint(false);
            }
        }
        sig.sprinting = self.sprint_news();
        // Double tap on jump: flight (§ 5.1). Spectator: flight imposed, reported to the server.
        let mut toggled = false;
        if self.may_fly && self.spectator {
            if !self.flying {
                self.flying = true;
                toggled = true;
                sig.flying = Some(true);
            }
        } else if self.may_fly && input.jump && !prev_jump && !was_auto {
            if self.fly_toggle == 0 {
                self.fly_toggle = 7;
            } else if !self.swimming {
                self.flying = !self.flying;
                toggled = true;
                sig.flying = Some(self.flying);
                self.fly_toggle = 0;
                if self.flying && self.on_ground {
                    self.jump_from_ground(w, t);
                }
            }
        }
        // Gliding: jump in the air (new press, outside flight toggle and outside ladder) with a
        // worn glider, off the ground, fluid, levitation and flight (`START_FALL_FLYING`).
        if input.jump && !toggled && !prev_jump && !self.on_climbable(w, t) && self.try_start_fall_flying() {
            sig.start_fall_flying = true;
        }
        // Shift in water: descent.
        if in_water && input.shift && !self.flying {
            self.vel[1] -= f64::from(0.04f32);
        }
        // Flight: ascent / descent (§ 5.2).
        if self.flying {
            let k = i32::from(input.jump) - i32::from(input.shift);
            if k != 0 {
                self.vel[1] += f64::from(k as f32 * self.fly_speed * 3.0);
            }
        }

        // --- Generic AI (§ 3) ---
        if self.fly_toggle > 0 {
            self.fly_toggle -= 1;
        }
        if self.flying {
            self.fall_distance = 0.0;
        }
        if self.jump_delay > 0 {
            self.jump_delay -= 1;
        }
        self.drop_tiny_velocity();
        // Inputs (§ 2.4): ×0.98, sneaking, "square" correction.
        if sx != 0.0 || fz != 0.0 {
            sx *= 0.98;
            fz *= 0.98;
            if let Some((k, _)) = self.using_item {
                sx *= k;
                fz *= k;
            }
            if self.crouching || self.crawling() {
                let k = self.attr("minecraft:sneaking_speed") as f32;
                sx *= k;
                fz *= k;
            }
            // A zero length once multiplied (sneaking speed or item use speed at 0) keeps the
            // input as it is, like the game: no division by zero.
            let l = (sx * sx + fz * fz).sqrt();
            if l > 0.0 {
                let (ax, az) = (sx.abs(), fz.abs());
                let ratio = ax.min(az) / ax.max(az);
                let nl = (l * (1.0 + ratio * ratio).sqrt()).min(1.0);
                sx = sx / l * nl;
                fz = fz / l * nl;
            }
        }
        // Jump (§ 4.5).
        if input.jump && !self.flying {
            let h = if self.lava_height > 0.0 { self.lava_height } else { self.water_height };
            let threshold = if self.eye_height() < 0.4 { 0.0 } else { 0.4 };
            let water_h = in_water && h > 0.0;
            let swim_up = (water_h && (!self.on_ground || h > threshold))
                || (self.lava_height > 0.0 && !(self.on_ground && h <= threshold));
            if swim_up {
                self.vel[1] += f64::from(0.04f32);
            } else if (self.on_ground || (water_h && h <= threshold)) && self.jump_delay == 0 {
                self.jump_from_ground(w, t);
                self.jump_delay = 10;
            }
        } else {
            self.jump_delay = 0;
        }
        // Gliding: the fall distance falls back to 1 as long as one does not descend fast.
        if self.fall_flying && self.vel[1] > -0.5 && self.fall_distance > 1.0 {
            self.fall_distance = 1.0;
        }
        let before_travel = self.bounding_box();
        // Movement, then effects of the blocks touched.
        self.travel(sx, fz, input, w, t);
        sig.stepped_on = self.block_effects(input, w, t);
        sig.landed_on = self.landed_on.take();
        sig.honey_slides = std::mem::take(&mut self.honey_slides);
        // Spin attack: countdown; an entity in the swept zone stops it (bounce of
        // −0.2 on a mob), otherwise a wall.
        if self.spin_attack_ticks > 0 {
            self.spin_attack_ticks -= 1;
            let now = self.bounding_box();
            let swept = Aabb {
                min: std::array::from_fn(|a| before_travel.min[a].min(now.min[a])),
                max: std::array::from_fn(|a| before_travel.max[a].max(now.max[a])),
            };
            let mut touched = self.nearby.iter().filter(|e| e.bb.intersects(&swept)).peekable();
            if touched.peek().is_some() {
                if touched.any(|e| e.living) {
                    self.spin_attack_ticks = 0;
                    self.vel = self.vel.map(|v| v * -0.2);
                }
            } else if self.horizontal_collision {
                self.spin_attack_ticks = 0;
            }
        }
        // End of AI: the flight stops on the ground (never as a spectator).
        if self.on_ground && self.flying && !self.spectator {
            self.flying = false;
            sig.flying = Some(false);
        }
        self.prev_jump = input.jump;
        self.prev_shift = input.shift;
        self.prev_forward = forward_now;
        // End-of-tick posture (after the movement).
        let cw = self.ctx(w, t);
        self.update_pose(&cw, input.shift);
        // World bounds in X and Z.
        self.pos[0] = self.pos[0].clamp(-2.999_999_9e7, 2.999_999_9e7);
        self.pos[2] = self.pos[2].clamp(-2.999_999_9e7, 2.999_999_9e7);
        sig
    }

    /// Jump factor of the occupied block, otherwise of the one that carries (honey: 0.5).
    fn block_jump_factor(&self, w: &dyn World, t: &Tables) -> f32 {
        let here = Self::state_at(w, self.block_pos());
        let factor = t.jump_factor.get(here as usize).copied().unwrap_or(1.0);
        if factor != 1.0 {
            return factor;
        }
        let b = Self::state_at(w, self.below(t, w, 0.500_001));
        t.jump_factor.get(b as usize).copied().unwrap_or(1.0)
    }

    /// Auto-jump (§ 2.6), after each movement: an obstacle of more than half a
    /// block and at most 1.2 blocks (+ 0.75 per jump boost level) in front, with no
    /// ceiling, triggers a jump at the next tick.
    fn update_auto_jump(&mut self, before: [f64; 3], input: Input, w: &dyn World, t: &Tables) {
        let moving = self.move_vec.0 != 0.0 || self.move_vec.1 != 0.0;
        if !self.auto_jump
            || self.auto_jump_time > 0
            || !self.on_ground
            || input.shift
            || !moving
            || self.block_jump_factor(w, t) < 1.0
        {
            return;
        }
        let xa = (self.pos[0] - before[0]) as f32;
        let za = (self.pos[2] - before[2]) as f32;
        let speed = self.attr("minecraft:movement_speed") as f32;
        let mut diff = [f64::from(xa), 0.0, f64::from(za)];
        let mut dist_sq = (diff[0] * diff[0] + diff[2] * diff[2]) as f32;
        if dist_sq <= 0.001 {
            let (ix, iz) = (speed * self.move_vec.0, speed * self.move_vec.1);
            let r = self.yaw * DEG;
            let (s, c) = (sin_t(r), cos_t(r));
            diff = [f64::from(ix * c - iz * s), 0.0, f64::from(iz * c + ix * s)];
            dist_sq = (diff[0] * diff[0] + diff[2] * diff[2]) as f32;
            if dist_sq <= 0.001 {
                return;
            }
        }
        let inv = 1.0 / dist_sq.sqrt();
        let dir = diff.map(|v| v * f64::from(inv));
        // Look (yaw and pitch), only x and z.
        let (p, y) = (self.pitch * DEG, -self.yaw * DEG);
        let (fx, fz) = (f64::from(sin_t(y) * cos_t(p)), f64::from(cos_t(y) * cos_t(p)));
        if ((fx * dir[0] + fz * dir[2]) as f32) < -0.15 {
            return;
        }
        // Highest top of the boxes of a cell (`None`: no box), in the thread's cell buffer.
        let path = collide::IsFreePath::current();
        let top_of_cell = |x: i32, y: i32, z: i32| {
            collide::with_cell(path, |out| {
                out.clear();
                w.collision(x, y, z, out);
                (!out.is_empty()).then(|| out.iter().fold(f64::NEG_INFINITY, |m, c| m.max(c.max[1])))
            })
        };
        let empty = |x: i32, y: i32, z: i32| top_of_cell(x, y, z).is_none();
        let bb = self.bounding_box();
        let (cx, cz) = (self.pos[0].floor() as i32, self.pos[2].floor() as i32);
        let mut ceil_y = bb.max[1].floor() as i32;
        if !empty(cx, ceil_y, cz) {
            return;
        }
        ceil_y += 1;
        if !empty(cx, ceil_y, cz) {
            return;
        }
        // Jump boost: + 0.75 per level.
        let jump_height = 1.2f32 + self.effects.jump_boost.map_or(0.0, |a| (a + 1) as f32 * 0.75);
        let look = (speed * 7.0).max(1.0 / inv);
        let begin = self.pos;
        let end = [begin[0] + f64::from(xa), begin[1], begin[2] + f64::from(za)];
        let seg_end = [0, 1, 2].map(|a| end[a] + dir[a] * f64::from(look));
        let (bw, bh) = self.dimensions();
        let (bw, bh) = (bw as f32, bh as f32);
        let lo = [0, 1, 2].map(|a| begin[a].min(seg_end[a] + if a == 1 { f64::from(bh) } else { 0.0 }));
        let hi = [0, 1, 2].map(|a| begin[a].max(seg_end[a] + if a == 1 { f64::from(bh) } else { 0.0 }));
        let grow = [f64::from(bw), 0.0, f64::from(bw)];
        let test = Aabb { min: [0, 1, 2].map(|a| lo[a] - grow[a]), max: [0, 1, 2].map(|a| hi[a] + grow[a]) };
        let lift = f64::from(0.51f32);
        let sb = [begin[0], begin[1] + lift, begin[2]];
        let se = [seg_end[0], seg_end[1] + lift, seg_end[2]];
        // Right side: direction × (0, 1, 0).
        let half = f64::from(bw * 0.5);
        let off = [-dir[2] * half, 0.0, dir[0] * half];
        let seg = |a: [f64; 3], b: [f64; 3]| Aabb {
            min: [0, 1, 2].map(|i| a[i].min(b[i])),
            max: [0, 1, 2].map(|i| a[i].max(b[i])),
        };
        let left = seg(sub(sb, off), sub(se, off));
        let right = seg([0, 1, 2].map(|i| sb[i] + off[i]), [0, 1, 2].map(|i| se[i] + off[i]));
        let mut boxes = std::mem::take(&mut self.boxes);
        boxes.clear();
        collide::collect_ordered(&self.ctx(w, t), &test, &mut boxes);
        // `None`: no jump (obstacle too high or ceiling above the head).
        let found = 'scan: {
            let mut obstacle = f32::from_bits(1);
            for b in &boxes {
                if !b.intersects(&left) && !b.intersects(&right) {
                    continue;
                }
                obstacle = b.max[1] as f32;
                let center = [0, 1, 2].map(|a| ((b.min[a] + b.max[a]) * 0.5).floor() as i32);
                let mut steps = 1;
                while (steps as f32) < jump_height {
                    let above = [center[0], center[1] + steps, center[2]];
                    if let Some(top) = top_of_cell(above[0], above[1], above[2]) {
                        obstacle = top as f32 + above[1] as f32;
                        if f64::from(obstacle) - self.pos[1] > f64::from(jump_height) {
                            break 'scan None;
                        }
                    }
                    if steps > 1 {
                        ceil_y += 1;
                        if !empty(cx, ceil_y, cz) {
                            break 'scan None;
                        }
                    }
                    steps += 1;
                }
                break;
            }
            Some(obstacle)
        };
        self.boxes = boxes;
        let Some(obstacle) = found else { return };
        if obstacle != f32::from_bits(1) {
            let dy = (f64::from(obstacle) - self.pos[1]) as f32;
            if dy > 0.5 && dy <= jump_height {
                self.auto_jump_time = 1;
            }
        }
    }

    fn jump_from_ground(&mut self, w: &dyn World, t: &Tables) -> bool {
        let factor = self.block_jump_factor(w, t);
        let p = self.attr("minecraft:jump_strength") as f32 * factor + self.jump_boost_power();
        if p <= 1.0e-5 {
            return false;
        }
        self.vel[1] = f64::from(p).max(self.vel[1]);
        if self.sprinting {
            let r = self.yaw * DEG;
            self.vel[0] += f64::from(-sin_t(r) * 0.2);
            self.vel[2] += f64::from(cos_t(r) * 0.2);
        }
        true
    }

    /// The speeds too small to count, forgotten at the start of the AI step: the two horizontal
    /// axes together, the vertical one alone.
    fn drop_tiny_velocity(&mut self) {
        if self.vel[0] * self.vel[0] + self.vel[2] * self.vel[2] < 9.0e-6 {
            self.vel[0] = 0.0;
            self.vel[2] = 0.0;
        }
        if self.vel[1].abs() < 0.003 {
            self.vel[1] = 0.0;
        }
    }

    /// One tick of a player as a server that only receives its positions simulates it, keys
    /// unknown but `shift`: currents, small speeds dropped, movement without input (friction,
    /// gravity, collisions), effects of the blocks touched. The caller places the body first (the
    /// client's position, look, pose and state) and keeps only its velocity and its ground flag.
    /// Returns the movement made, if any: its start, its end, and what was wanted before the
    /// collisions.
    #[allow(clippy::type_complexity)]
    pub fn server_tick(&mut self, shift: bool, w: &dyn World, t: &Tables) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
        let input = Input { shift, ..Input::default() };
        self.server_side = true;
        self.old_pos = self.pos;
        self.descending = shift;
        self.was_in_powder_snow = self.in_powder_snow;
        self.in_powder_snow = false;
        if self.spectator {
            self.on_ground = false;
        }
        self.update_support(&self.ctx(w, t));
        self.update_fluids(w, t);
        self.drop_tiny_velocity();
        self.travel(0.0, 0.0, input, w, t);
        let moved = self.moves.last().copied();
        self.block_effects(input, w, t);
        self.landed_on = None;
        self.honey_slides = 0;
        moved
    }

    /// The movement `d` told by the player's client, for the body the server simulates: held by the
    /// last block crossed (cobweb and the like), it is slowed down, once, and loses its velocity.
    pub fn server_told_movement(&mut self, d: [f64; 3]) -> [f64; 3] {
        if l2(self.stuck) <= 1.0e-7 {
            return d;
        }
        self.vel = [0.0; 3];
        let held = std::mem::take(&mut self.stuck);
        std::array::from_fn(|k| d[k] * held[k])
    }

    /// End of the movement told by the player's client, wanted as `d` and made as `m` up to where the
    /// body stands: the block there slows the velocity the server holds.
    pub fn server_told_end(&mut self, d: [f64; 3], m: [f64; 3], w: &dyn World, t: &Tables) {
        self.server_side = true;
        if d[1] != 0.0 {
            self.on_ground = d[1] < 0.0 && d[1] != m[1];
        }
        self.update_support(&self.ctx(w, t));
        self.slow_by_block(w, t);
    }

    /// The jump a server recognizes in its player's movement (it left the ground upwards): the
    /// velocity of a jump from where the body stands. False if it has no strength to jump.
    pub fn server_jump(&mut self, w: &dyn World, t: &Tables) -> bool {
        self.update_support(&self.ctx(w, t));
        self.jump_from_ground(w, t)
    }

    /// Jump boost bonus: 0.1 × (amplifier + 1).
    fn jump_boost_power(&self) -> f32 {
        self.effects.jump_boost.map_or(0.0, |a| 0.1 * (a as f32 + 1.0))
    }

    /// Effective gravity: capped at 0.01 when descending under slow falling.
    fn effective_gravity(&self) -> f64 {
        let g = self.attr("minecraft:gravity");
        if self.vel[1] <= 0.0 && self.effects.slow_falling { g.min(0.01) } else { g }
    }

    /// Push towards the nearest free cell when the corner (`x`, `z`) is in a block that
    /// suffocates: speed of 0.1 towards the nearest free face (west, east, north, south).
    fn move_towards_closest_space(&mut self, w: &dyn World, t: &Tables, x: f64, z: f64) {
        let p = [x.floor() as i32, self.pos[1].floor() as i32, z.floor() as i32];
        if !self.suffocates_at(w, t, p[0], p[2]) {
            return;
        }
        let (xd, zd) = (x - f64::from(p[0]), z - f64::from(p[2]));
        let mut best: Option<(usize, i32)> = None;
        let mut closest = f64::MAX;
        // (axis 0 = x, 2 = z; step)
        for (axis, step) in [(0usize, -1i32), (0, 1), (2, -1), (2, 1)] {
            let d = if axis == 0 { xd } else { zd };
            let edge = if step > 0 { 1.0 - d } else { d };
            let (nx, nz) = if axis == 0 { (p[0] + step, p[2]) } else { (p[0], p[2] + step) };
            if edge < closest && !self.suffocates_at(w, t, nx, nz) {
                closest = edge;
                best = Some((axis, step));
            }
        }
        if let Some((axis, step)) = best {
            self.vel[axis] = 0.1 * f64::from(step);
        }
    }

    /// A suffocating block touches the column (`x`, `z`) over the height of the player's box.
    fn suffocates_at(&self, w: &dyn World, t: &Tables, x: i32, z: i32) -> bool {
        let bb = self.bounding_box();
        let test = Aabb {
            min: [f64::from(x), bb.min[1], f64::from(z)],
            max: [f64::from(x) + 1.0, bb.max[1], f64::from(z) + 1.0],
        }
        .deflate(1.0e-7);
        let lo = test.min.map(|v| v.floor() as i32);
        let hi = test.max.map(|v| v.floor() as i32);
        // The thread's cell buffer: four columns at every tick, standing on a block that always
        // suffocates (farmland, dirt path, soul sand, mud) reads one with boxes.
        collide::with_cell(collide::IsFreePath::current(), |cell| {
            for y in lo[1]..=hi[1] {
                for cz in lo[2]..=hi[2] {
                    for cx in lo[0]..=hi[0] {
                        let Some(s) = w.state(cx, y, cz) else { continue };
                        if !t.suffocating(s) || w.open_lid(cx, y, cz) {
                            continue;
                        }
                        cell.clear();
                        w.collision(cx, y, cz, cell);
                        let o = [f64::from(cx), f64::from(y), f64::from(cz)];
                        if cell.iter().any(|b| b.offset(o[0], o[1], o[2]).intersects(&test)) {
                            return true;
                        }
                    }
                }
            }
            false
        })
    }

    /// Acceleration according to the yaw (§ 4.3 step 3).
    fn accelerate(&mut self, sx: f32, fz: f32, a: f32) {
        let (mut ex, mut ez) = (f64::from(sx), f64::from(fz));
        let l2 = ex * ex + ez * ez;
        if l2 < 1.0e-7 {
            return;
        }
        if l2 > 1.0 {
            let l = l2.sqrt();
            ex /= l;
            ez /= l;
        }
        ex *= f64::from(a);
        ez *= f64::from(a);
        let r = self.yaw * DEG;
        let (s, c) = (f64::from(sin_t(r)), f64::from(cos_t(r)));
        self.vel[0] += ex * c - ez * s;
        self.vel[2] += ez * c + ex * s;
    }

    fn corrected(x: f32, m: f64) -> f32 {
        (1.0 - (1.0 - x) * m as f32).clamp(0.0, 1.0)
    }

    fn travel(&mut self, sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables) {
        // Slow falling or levitation: the fall distance restarts from zero.
        if self.effects.slow_falling || self.effects.levitation.is_some() {
            self.fall_distance = 0.0;
        }
        if (self.water_height > 0.0 || self.lava_height > 0.0) && !self.flying {
            let g = self.effective_gravity();
            return self.travel_fluid(sx, fz, input, w, t, g);
        }
        // Creative flight: the previous vertical speed, × 0.6, replaces that of the movement.
        let fly_vy = self.vel[1];
        if self.fall_flying {
            self.travel_fall_flying(sx, fz, input, w, t);
        } else {
            self.travel_in_air(sx, fz, input, w, t);
        }
        if self.flying {
            self.vel[1] = fly_vy * 0.6;
        }
    }

    /// Gliding (§ elytra): on a ladder, normal movement and end of the flight; otherwise
    /// lift according to the pitch, conversion of the fall into speed, friction 0.99/0.98/0.99.
    fn travel_fall_flying(&mut self, sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables) {
        if self.on_climbable(w, t) {
            self.travel_in_air(sx, fz, input, w, t);
            self.fall_flying = false;
            return;
        }
        self.vel = glide_velocity(self.vel, self.yaw, self.pitch, self.effective_gravity());
        self.move_with_collisions(sx, fz, input, w, t);
    }

    /// Movement in open air or on the ground (§ 4.3), ladders included (§ 7.1).
    fn travel_in_air(&mut self, sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables) {
        let speed = self.attr("minecraft:movement_speed") as f32;
        // Slowing block, read before the movement (also used for the "chunk loaded" test).
        let fp = self.below(t, w, 0.500_001);
        let fb = if self.on_ground {
            let s = Self::state_at(w, fp);
            Self::corrected(
                t.friction.get(s as usize).copied().unwrap_or(0.6),
                self.attr("minecraft:friction_modifier"),
            )
        } else {
            1.0
        };
        let a = if self.on_ground {
            if f64::from(fb) > 0.6 { speed * (0.216_000_02 / (fb * fb * fb)) } else { speed }
        } else if self.flying {
            if self.sprinting { self.fly_speed * 2.0 } else { self.fly_speed }
        } else if self.sprinting {
            0.025_999_999
        } else {
            0.02
        };
        self.accelerate(sx, fz, a);
        // Ladder (§ 7.1): 0.15 bounds in `f32`; Shift holds back the descent, except in a
        // scaffolding (one goes down by sneaking there).
        if self.on_climbable(w, t) {
            self.fall_distance = 0.0;
            let m = f64::from(0.15f32);
            self.vel[0] = self.vel[0].clamp(-m, m);
            self.vel[2] = self.vel[2].clamp(-m, m);
            self.vel[1] = self.vel[1].max(-m);
            let in_scaffolding = t.is_scaffolding(Self::state_at(w, self.block_pos()));
            if self.vel[1] < 0.0 && !in_scaffolding && input.shift {
                self.vel[1] = 0.0;
            }
        }
        self.move_with_collisions(sx, fz, input, w, t);
        // Ascent: ladder (judged at the new position) or powder snow in leather boots.
        if (self.horizontal_collision || input.jump)
            && (self.on_climbable(w, t) || (self.was_in_powder_snow && self.leather_boots))
        {
            self.vel[1] = 0.2;
        }
        // Gravity (levitation: towards 0.05 × (amplifier + 1) instead); chunk absent:
        // -0.1 above the bottom of the world, 0 below.
        if let Some(a) = self.effects.levitation {
            self.vel[1] += (0.05 * f64::from(a + 1) - self.vel[1]) * 0.2;
        } else if w.state(fp[0], fp[1], fp[2]).is_some() {
            self.vel[1] -= self.effective_gravity();
        } else {
            self.vel[1] = if self.pos[1] > f64::from(w.min_y()) { -0.1 } else { 0.0 };
        }
        // Friction.
        let air_m = self.attr("minecraft:air_drag_modifier");
        let air = Self::corrected(0.91, air_m);
        let h = f64::from(fb * air);
        self.vel[0] *= h;
        self.vel[2] *= h;
        self.vel[1] *= f64::from(Self::corrected(0.98, air_m));
    }

    /// Hooked rocket (its tick): while gliding, the speed tends towards 1.5 × the look.
    fn rocket_boost(&mut self) {
        if !self.fall_flying {
            return;
        }
        let look = view_vector(self.pitch, self.yaw);
        for (v, l) in self.vel.iter_mut().zip(look) {
            *v += l * 0.1 + (l * 1.5 - *v) * 0.5;
        }
    }

    /// Pushes received from neighbouring entities (entity push or the boat's): the local
    /// player moves away from each one, if pushable (neither spectator nor on a ladder).
    fn pushed_by_neighbours(&mut self, w: &dyn World, t: &Tables) {
        if self.nearby.is_empty() || self.spectator || self.on_climbable(w, t) {
            return;
        }
        let bb = self.bounding_box();
        let nearby = std::mem::take(&mut self.nearby);
        for e in &nearby {
            let touching = match e.pusher {
                Pusher::None => false,
                Pusher::Living => e.bb.intersects(&bb),
                Pusher::Boat => {
                    let inflated = Aabb {
                        min: [
                            e.bb.min[0] - f64::from(0.2f32),
                            e.bb.min[1] + 0.01f32 as f64,
                            e.bb.min[2] - f64::from(0.2f32),
                        ],
                        max: [
                            e.bb.max[0] + f64::from(0.2f32),
                            e.bb.max[1] - 0.01f32 as f64,
                            e.bb.max[2] + f64::from(0.2f32),
                        ],
                    };
                    inflated.intersects(&bb) && bb.min[1] <= e.bb.min[1]
                }
            };
            if touching {
                self.push_away_from(e.pos);
            }
        }
        self.nearby = nearby;
    }

    /// Separation from a neighbouring entity at `p`.
    fn push_away_from(&mut self, p: [f64; 3]) {
        let (mut xa, mut za) = (p[0] - self.pos[0], p[2] - self.pos[2]);
        let mut dd = xa.abs().max(za.abs());
        if dd >= f64::from(0.01f32) {
            dd = dd.sqrt();
            xa /= dd;
            za /= dd;
            let pow = (1.0 / dd).min(1.0);
            xa *= pow;
            za *= pow;
            xa *= f64::from(0.05f32);
            za *= f64::from(0.05f32);
            self.push([-xa, 0.0, -za]);
        }
    }

    /// New player after respawn without keeping entity data: gliding,
    /// spin attack, powder snow and posture restart from their initial value.
    fn reset_entity_state(&mut self) {
        self.fall_flying = false;
        self.spin_attack = false;
        self.spin_attack_ticks = 0;
        self.in_powder_snow = false;
        self.was_in_powder_snow = false;
        self.pose = Pose::Standing;
    }

    /// Starts gliding if possible: not already gliding,
    /// glider worn, off the ground, without levitation or creative flight, out of water and lava.
    fn try_start_fall_flying(&mut self) -> bool {
        let can_glide = !self.on_ground && self.effects.levitation.is_none() && self.glider && !self.flying;
        let in_liquid = self.water_height > 0.0 || self.lava_height > 0.0;
        if !self.fall_flying && can_glide && !in_liquid {
            self.fall_flying = true;
            true
        } else {
            false
        }
    }

    /// Riptide trident released: momentum of `strength` along the look axis,
    /// 20 ticks of spin attack and, on the ground, a 1.2 movement upwards. `shift`:
    /// Shift held (caution at the edge during this movement).
    pub fn riptide(&mut self, strength: f32, shift: bool, w: &dyn World, t: &Tables) {
        self.push(riptide_push(self.yaw, self.pitch, strength));
        self.spin_attack_ticks = 20;
        if self.on_ground {
            let input = Input { shift, ..Default::default() };
            self.descending = shift;
            self.move_by([0.0, f64::from(1.199_999_9f32), 0.0], 0.0, 0.0, input, w, t);
        }
    }

    fn travel_fluid(&mut self, sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables, g: f64) {
        let falling = self.vel[1] <= 0.0;
        let y0 = self.pos[1];
        if self.water_height > 0.0 {
            // Swimming: vertical adjustment according to the look (§ 8.3).
            if self.swimming {
                let ly = f64::from(-sin_t(self.pitch * DEG));
                let k = if ly < -0.2 { 0.085 } else { 0.06 };
                let p = self.block_pos();
                let above = Self::state_at(w, [p[0], (self.pos[1] + 0.9).floor() as i32, p[2]]);
                if ly <= 0.0 || input.jump || t.fluids.fluid(above) != Fluid::None {
                    self.vel[1] += (ly - self.vel[1]) * k;
                }
            }
            let mut fh: f32 = if self.sprinting { 0.9 } else { 0.8 };
            let mut a: f32 = 0.02;
            let mut eff = self.attr("minecraft:water_movement_efficiency") as f32;
            if !self.on_ground {
                eff *= 0.5;
            }
            if eff > 0.0 {
                fh += (0.546_000_06 - fh) * eff;
                a += (self.attr("minecraft:movement_speed") as f32 - a) * eff;
            }
            // Dolphin's grace: water friction at 0.96.
            if self.effects.dolphins_grace {
                fh = 0.96;
            }
            self.accelerate(sx, fz, a);
            self.move_with_collisions(sx, fz, input, w, t);
            if self.horizontal_collision && self.on_climbable(w, t) {
                self.vel[1] = 0.2;
            }
            self.vel[0] *= f64::from(fh);
            self.vel[1] *= f64::from(0.8f32);
            self.vel[2] *= f64::from(fh);
            self.fluid_gravity(g, falling);
        } else {
            self.accelerate(sx, fz, 0.02);
            self.move_with_collisions(sx, fz, input, w, t);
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
        // Leaving the fluid, on purpose only.
        if self.horizontal_collision && (input.jump || self.swimming) {
            let b = self.bounding_box().offset(
                self.vel[0],
                self.vel[1] + f64::from(0.6f32) - self.pos[1] + y0,
                self.vel[2],
            );
            if is_free(&self.ctx(w, t), &b) && !box_has_fluid(w, t, &b) {
                self.vel[1] = f64::from(0.3f32);
            }
        }
    }

    fn fluid_gravity(&mut self, g: f64, falling: bool) {
        if g == 0.0 || self.sprinting {
            return;
        }
        if falling && (self.vel[1] - 0.005).abs() >= 0.003 && (self.vel[1] - g / 16.0).abs() < 0.003 {
            self.vel[1] = -0.003;
        } else {
            self.vel[1] -= g / 16.0;
        }
    }

    /// Height of immersed water and lava, eyes in water (§ 8.1, without current).
    fn update_fluids(&mut self, w: &dyn World, t: &Tables) {
        let eye_y = self.pos[1] + self.eye_height();
        let (water, lava, eyes) =
            scan_fluids(w, t, &self.bounding_box(), self.pos, eye_y, !self.flying, self.fast_lava, &mut self.vel);
        self.water_height = water;
        self.lava_height = lava;
        self.eyes_in_water = eyes;
        self.crossed_water = false;
    }

    /// Movement of the velocity with collisions (§ 6.2), flags and speed factor.
    fn move_with_collisions(&mut self, sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables) {
        self.move_by(self.vel, sx, fz, input, w, t);
    }

    /// Movement `d` with collisions (`move(SELF, d)`).
    fn move_by(&mut self, d: [f64; 3], sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables) {
        self.move_typed(d, sx, fz, input, w, t, MoveBy::Own);
    }

    /// Push by another entity (a shulker opening into the player): an ordinary movement,
    /// multiplied by the slowdown of the tick, without the caution at the edge (kept for the
    /// player's own movement), recorded for the block effects of the next tick. A spectator
    /// (no physics) is left in place, like the game skips it.
    pub fn shove(&mut self, d: [f64; 3], w: &dyn World, t: &Tables) {
        if self.spectator {
            return;
        }
        let input = Input { shift: self.descending, ..Input::default() };
        self.move_typed(d, 0.0, 0.0, input, w, t, MoveBy::Other);
    }

    /// Piston push (`move(PISTON, d)`) at game tick `time`: cap of 0.51 per axis and
    /// per tick, blocking (cobweb…) cancelled without reducing the push, no caution at the edge; then
    /// effects of the blocks crossed by this movement alone, which is not kept for the tick
    /// (the last one recorded is removed, even if it is not its own, like the game). `w` must
    /// ignore the pushing block in its direction (`noclip`).
    pub fn piston_move(&mut self, d: [f64; 3], time: i64, w: &dyn World, t: &Tables) {
        let input = Input { shift: self.descending, ..Input::default() };
        let from = self.pos;
        // Spectator (no physics): moved as is, without a cap.
        let d = if self.spectator { d } else { self.piston_deltas.limit(time, d) };
        // Push capped to zero: no movement, but block effects (zero segment) and
        // removal of the last one recorded all the same, like the game.
        if self.spectator || d != [0.0; 3] {
            self.move_typed(d, 0.0, 0.0, input, w, t, MoveBy::Piston);
        }
        self.moves.pop();
        // Block effects of the push's segment alone; the movements of the tick stay recorded.
        if !self.spectator {
            let on = self.below(t, w, 0.2);
            self.step_effect(input, w, t);
            let push = [(from, self.pos, [0.0; 3])];
            self.cross_moves(&push, w, t);
            self.fall_and_land(&push, on, w, t);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn move_typed(&mut self, d: [f64; 3], sx: f32, fz: f32, input: Input, w: &dyn World, t: &Tables, by: MoveBy) {
        let piston = by == MoveBy::Piston;
        let before = self.pos;
        let mut d = d;
        // Spectator: passes through everything, collision flags false, nothing else (§ 6.2, step 0).
        if self.spectator {
            for (p, v) in self.pos.iter_mut().zip(d) {
                *p += v;
            }
            self.horizontal_collision = false;
            self.vertical_collision = false;
            self.minor_collision = false;
            return;
        }
        if l2(self.stuck) > 1.0e-7 {
            if !piston {
                for (v, k) in d.iter_mut().zip(self.stuck) {
                    *v *= k;
                }
            }
            self.stuck = [0.0; 3];
            self.vel = [0.0; 3];
        }
        let step = self.attr("minecraft:step_height");
        // Collision searches with the player's context (scaffolding, powder snow).
        let cw = self.ctx(w, t);
        // Caution at the edge (§ 6.4): the player's own movement only.
        if by == MoveBy::Own && !self.flying && d[1] <= 0.0 && input.shift && self.above_ground(&cw, step) {
            d = self.back_off_edge(d, &cw, step);
        }
        let start = self.bounding_box();
        let m = collide::resolve(&cw, &start, d, self.on_ground, step);
        if l2(m) > 1.0e-7 || l2(d) - l2(m) < 1.0e-7 {
            let from = self.pos;
            for (p, v) in self.pos.iter_mut().zip(m) {
                *p += v;
            }
            if self.moves.len() >= 100 {
                let second = self.moves.remove(1);
                self.moves[0].1 = second.1;
            }
            self.moves.push((from, self.pos, d));
        }
        let cx = (d[0] - m[0]).abs() >= 1.0e-5;
        let cz = (d[2] - m[2]).abs() >= 1.0e-5;
        self.horizontal_collision = cx || cz;
        // Its own client looks for the ground at every movement, a server only at those with a height.
        if d[1] != 0.0 || !self.server_side {
            self.vertical_collision = d[1] != m[1];
            self.on_ground = self.vertical_collision && d[1] < 0.0;
        }
        self.update_support(&self.ctx(w, t));
        self.minor_collision = self.horizontal_collision && {
            let r = self.yaw * DEG;
            let (s, c) = (sin_t(r), cos_t(r));
            let (gx, gz) = (f64::from(sx * c - fz * s), f64::from(fz * c + sx * s));
            let (g2, m2) = (gx * gx + gz * gz, m[0] * m[0] + m[2] * m[2]);
            if g2 >= f64::from(1.0e-5f32) && m2 >= f64::from(1.0e-5f32) {
                let cos = (gx * m[0] + gz * m[2]) / (g2.sqrt() * m2.sqrt());
                cos.clamp(-1.0, 1.0).acos() < f64::from(0.139_626_34f32)
            } else {
                false
            }
        };
        // Stop on the blocked axis and bounces (§ 6.7).
        if (d[1] != 0.0 && self.vertical_collision) || self.horizontal_collision {
            self.restitute(cx, cz, m, input, w, t);
        }
        self.slow_by_block(w, t);
        self.update_auto_jump(before, input, w, t);
    }

    /// Speed factor of the block (§ 4.4): none in flight nor while gliding.
    fn slow_by_block(&mut self, w: &dyn World, t: &Tables) {
        if !self.flying && !self.fall_flying {
            // Occupied block, otherwise (outside a water block and bubble column) the slowing one.
            let here = Self::state_at(w, self.block_pos());
            let mut f = t.speed_factor.get(here as usize).copied().unwrap_or(1.0);
            if !t.speed_factor_here_only(here) && f == 1.0 {
                let b = Self::state_at(w, self.below(t, w, 0.500_001));
                f = t.speed_factor.get(b as usize).copied().unwrap_or(1.0);
            }
            let eff = self.attr("minecraft:movement_efficiency") as f32;
            let f = f + (1.0 - f) * eff;
            self.vel[0] *= f64::from(f);
            self.vel[2] *= f64::from(f);
        }
    }

    /// Stop on the blocked axes, or bounce (§ 6.7). A zero vertical speed with a bounciness above 0
    /// (a push or a step-up counted as a vertical impact) gives a non-finite result: the game
    /// refuses such a velocity as a whole, the current one stays, horizontal axes included.
    fn restitute(&mut self, cx: bool, cz: bool, m: [f64; 3], input: Input, w: &dyn World, t: &Tables) {
        let v = self.vel;
        let mut out = v;
        let mut r = if input.shift { 0.0 } else { self.attr("minecraft:bounciness") };
        if cx {
            out[0] = -v[0] * r;
        }
        if cz {
            out[2] = -v[2] * r;
        }
        let mut bounced = r > 0.0 && (cx || cz);
        if self.vertical_collision {
            let g = self.effective_gravity();
            if self.on_ground {
                let s = Self::state_at(w, self.below(t, w, 0.2));
                r = if -v[1] > g && !input.shift && !t.suppresses_bounce(s) {
                    r.max(f64::from(t.bounce.get(s as usize).copied().unwrap_or(0.0)))
                } else {
                    0.0
                };
            }
            let (gc, drag) = if r > 0.0 {
                let p = m[1] / v[1];
                let air = f64::from(Self::corrected(0.98, self.attr("minecraft:air_drag_modifier")));
                (p * g, 1.0 + p * (air - 1.0))
            } else {
                (0.0, 1.0)
            };
            out[1] = (gc - v[1]) * drag * r;
            bounced |= r > 0.0;
        }
        self.bounced |= bounced;
        if out.iter().all(|c| c.is_finite()) {
            self.vel = out;
        }
    }

    /// Effects of the blocks touched during the tick (§ 7.2): walking on slime, then crossed
    /// blocks (cobweb, berries, powder snow, honey, bubble columns). Returns the block walked on
    /// without sneaking (see [`Signals::stepped_on`]).
    fn block_effects(&mut self, input: Input, w: &dyn World, t: &Tables) -> Option<[i32; 3]> {
        // Spectator: insensitive to blocks (no physics).
        if self.spectator {
            self.moves.clear();
            return None;
        }
        let on = self.below(t, w, 0.2);
        let stepped_on = self.step_effect(input, w, t);
        let mut moves = std::mem::take(&mut self.moves);
        match moves.last() {
            None => moves.push((self.old_pos, self.pos, [0.0; 3])),
            Some(l) if l2(sub(l.1, self.pos)) > f64::from(9.999_999_4e-11f32) => moves.push((l.1, self.pos, [0.0; 3])),
            _ => {}
        }
        self.cross_moves(&moves, w, t);
        self.fall_and_land(&moves, on, w, t);
        moves.clear();
        self.moves = moves;
        stepped_on
    }

    /// The fall of the movements `moves`, once their blocks acted, then the landing on the block `on`
    /// (under the feet before those blocks acted).
    fn fall_and_land(&mut self, moves: &[([f64; 3], [f64; 3], [f64; 3])], on: [i32; 3], w: &dyn World, t: &Tables) {
        let dy = moves.iter().map(|m| m.1[1] - m.0[1]).sum::<f64>();
        if self.fall_distance > 0.0 || dy < 0.0 {
            let bb = self.bounding_box();
            let (pos, mut seen) = (self.pos, std::mem::take(&mut self.seen));
            let path = moves.iter().map(|&(a, b, d)| (a, b, (d != [0.0; 3]).then_some(d)));
            let box_at = |p: [f64; 3]| bb.offset(p[0] - pos[0], p[1] - pos[1], p[2] - pos[2]);
            let crossed = crossed_by_fall(path, box_at, |_| false, &mut seen, w, t);
            self.seen = seen;
            if crossed.forgotten {
                self.fall_distance = 0.0;
            }
            self.crossed_water |= crossed.water;
            let water = self.crossed_water || self.water_height > 0.0;
            self.fall_distance = fall_after(self.fall_distance, dy, water, self.lava_height > 0.0);
        }
        if self.on_ground {
            if self.fall_distance > 0.0 {
                self.landed_on = Some((on, self.fall_distance));
            }
            self.fall_distance = 0.0;
        }
    }

    /// Walking on slime (slows down unless sneaking); returns the block walked on without sneaking.
    fn step_effect(&mut self, input: Input, w: &dyn World, t: &Tables) -> Option<[i32; 3]> {
        if !self.on_ground {
            return None;
        }
        let under = self.below(t, w, 0.2);
        let s = Self::state_at(w, under);
        let vy = self.vel[1].abs();
        if t.inside(s) == inside::SLIME && vy < 0.1 && !input.shift {
            let k = 0.4 + vy * 0.2;
            self.vel[0] *= k;
            self.vel[2] *= k;
        }
        (!input.shift).then_some(under)
    }

    /// Blocks crossed by the movements `moves` (start, end, requested movement), each cell once.
    fn cross_moves(&mut self, moves: &[([f64; 3], [f64; 3], [f64; 3])], w: &dyn World, t: &Tables) {
        let mut seen = std::mem::take(&mut self.seen);
        seen.clear();
        for &(from, to, d) in moves {
            if l2(d) > 0.0 {
                // Axis by axis: Y, then X and Z, the smaller of the two last.
                let order = if d[0].abs() < d[2].abs() { [1, 2, 0] } else { [1, 0, 2] };
                let travel = sub(to, from);
                let mut p = from;
                for a in order {
                    if travel[a] != 0.0 {
                        let mut q = p;
                        q[a] += travel[a];
                        self.inside_between(p, q, &mut seen, w, t);
                        p = q;
                    }
                }
            } else {
                self.inside_between(from, to, &mut seen, w, t);
            }
        }
        self.seen = seen;
    }

    /// Blocks swept by the box (shrunk by 1e-5) between `from` and `to`. The segments
    /// follow a single axis: the envelope of the two boxes is exactly the swept zone.
    fn inside_between(&mut self, from: [f64; 3], to: [f64; 3], seen: &mut Vec<[i32; 3]>, w: &dyn World, t: &Tables) {
        let (wd, h) = self.dimensions();
        let e = f64::from(1.0e-5f32);
        let r = wd / 2.0;
        let at = |p: [f64; 3]| Aabb {
            min: [p[0] - r + e, p[1] + e, p[2] - r + e],
            max: [p[0] + r - e, p[1] + h - e, p[2] + r - e],
        };
        let (a, b) = (at(from), at(to));
        let lo: [i32; 3] = std::array::from_fn(|i| a.min[i].min(b.min[i]).floor() as i32);
        let hi: [i32; 3] = std::array::from_fn(|i| a.max[i].max(b.max[i]).floor() as i32);
        let far = l2(sub(to, from)) > 0.999_990_000_000_252_6f64.powi(2);
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let s = Self::state_at(w, [x, y, z]);
                    let k = t.inside(s);
                    if k == inside::NONE || k == inside::SLIME || seen.contains(&[x, y, z]) {
                        continue;
                    }
                    seen.push([x, y, z]);
                    let (fx, fy, fz) = (f64::from(x), f64::from(y), f64::from(z));
                    let cell = Aabb { min: [fx, fy, fz], max: [fx + 1.0, fy + 1.0, fz + 1.0] };
                    self.inside_effect(k, [x, y, z], far || b.intersects(&cell), w, t);
                }
            }
        }
    }

    fn inside_effect(&mut self, k: u8, c: [i32; 3], precise: bool, w: &dyn World, t: &Tables) {
        let stuck = |p: &mut Self, m: [f64; 3]| {
            if !p.flying {
                p.fall_distance = 0.0;
                p.stuck = m;
            }
        };
        match k {
            // Weaving: the cobweb slows down half as much horizontally, five times less vertically.
            inside::WEB if self.effects.weaving => stuck(self, [0.5, 0.25, 0.5]),
            inside::WEB => stuck(self, [0.25, f64::from(0.05f32), 0.25]),
            inside::BERRY_BUSH => stuck(self, [f64::from(0.8f32), 0.75, f64::from(0.8f32)]),
            inside::POWDER_SNOW => {
                // Freeze: in powder snow this tick (used for climbing in leather boots).
                self.in_powder_snow = true;
                if t.inside(Self::state_at(w, self.block_pos())) == inside::POWDER_SNOW {
                    stuck(self, [f64::from(0.9f32), 1.5, f64::from(0.9f32)]);
                }
            }
            inside::HONEY => {
                let w = self.dimensions().0 as f32;
                if let Some(v) = honey_slide(self.pos, self.vel, self.on_ground, w, c) {
                    self.vel = v;
                    self.fall_distance = 0.0;
                    self.honey_slides = self.honey_slides.saturating_add(1);
                }
            }
            inside::BUBBLE_COLUMN | BUBBLES_DOWN if precise && !self.flying => {
                let down = k == BUBBLES_DOWN;
                let up = Self::state_at(w, [c[0], c[1] + 1, c[2]]);
                let open = t.shape(up).is_empty() && t.fluids.fluid(up) == Fluid::None;
                let vy = self.vel[1];
                self.vel[1] = match (open, down) {
                    (true, true) => (vy - 0.03).max(-0.9),
                    (true, false) => (vy + 0.1).min(1.8),
                    (false, true) => (vy - 0.03).max(-0.3),
                    (false, false) => (vy + 0.06).min(0.7),
                };
            }
            _ => {}
        }
    }

    fn above_ground(&self, w: &dyn World, step: f64) -> bool {
        self.on_ground || (self.fall_distance < step && !self.can_fall(w, 0.0, 0.0, step - self.fall_distance))
    }

    fn can_fall(&self, w: &dyn World, dx: f64, dz: f64, h: f64) -> bool {
        let b = self.bounding_box();
        let probe = Aabb {
            min: [b.min[0] + 1.0e-7 + dx, b.min[1] - h - 1.0e-7, b.min[2] + 1.0e-7 + dz],
            max: [b.max[0] - 1.0e-7 + dx, b.min[1], b.max[2] - 1.0e-7 + dz],
        };
        is_free(w, &probe)
    }

    fn back_off_edge(&self, d: [f64; 3], w: &dyn World, step: f64) -> [f64; 3] {
        const S: f64 = 0.05;
        let (mut dx, mut dz) = (d[0], d[2]);
        let shrink = |v: &mut f64, sign: f64| {
            if v.abs() <= S {
                *v = 0.0;
            } else {
                *v -= sign * S;
            }
        };
        while dx != 0.0 && self.can_fall(w, dx, 0.0, step) {
            shrink(&mut dx, d[0].signum());
        }
        while dz != 0.0 && self.can_fall(w, 0.0, dz, step) {
            shrink(&mut dz, d[2].signum());
        }
        while dx != 0.0 && dz != 0.0 && self.can_fall(w, dx, dz, step) {
            shrink(&mut dx, d[0].signum());
            shrink(&mut dz, d[2].signum());
        }
        [dx, d[1], dz]
    }

    /// Main supporting block (§ 6.5, without the second offset search).
    fn update_support(&mut self, w: &dyn World) {
        self.support = if self.on_ground { support_of(w, &self.bounding_box(), self.pos) } else { None };
    }
}

#[cfg(test)]
mod opt_tables_tests;
#[cfg(test)]
mod tests;
