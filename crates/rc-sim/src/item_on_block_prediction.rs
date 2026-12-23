//! Held item used on a block that left it the click, predicted by the client.
//!
//! The game's client runs the item's use on its own copy of the world: it knows at once whether
//! the arm swings, whether a unit of the stack goes, what a tool makes of the block. The entity
//! an item puts down, its sound and a tool's wear come from the server. Blocks placed by an item,
//! bone meal, the brush and fire have their own predictions.

use rc_data::{PropKey, VersionData};
use rc_physics::Aabb;
use serde_json::Value;

use crate::blocks::growth::{transform_particle_event, transform_sound};
use crate::blocks::rules::*;
use crate::blocks::{Dir, Kind, P, above, rel};
use crate::click_prediction::HeldFacts;
use crate::decoration::cushion::{CushionRules, buried, cells, cushion_box, low_slice, next_deflated};
use crate::decoration::{frame_box, painting_box};
use crate::placement_prediction::{ClientReader, ClientWorld, PlacementPredictor};

/// World event of the wax particles.
const WAX_ON_EVENT: i32 = 3003;
/// Age of the climbing plants' tip at which it stops growing.
const LAST_AGE: i32 = 25;

/// What stands around, as the client knows it. Boxes are given by their lowest and highest corner.
pub trait Surroundings: ClientWorld {
    /// An entity other than a spectator, the player included, touches the box.
    fn entity_in(&self, min: [f64; 3], max: [f64; 3]) -> bool;
    /// A painting (`true`) or a frame that `stops` accepts, hung on this face, touches the box.
    fn hanging_in(&self, min: [f64; 3], max: [f64; 3], stops: &dyn Fn(bool, u8) -> bool) -> bool;
    /// The block at `p` suffocates what is inside.
    fn suffocates(&self, p: [i32; 3]) -> bool;
}

/// Use of the held item on a block.
pub struct ItemOnBlock<'a> {
    pub pos: [i32; 3],
    /// Clicked face, game order (down, up, north, south, west, east).
    pub face: u8,
    /// Point hit, world coordinates.
    pub at: [f64; 3],
    pub eye: [f64; 3],
    /// Identifier of the item (`minecraft:compass`).
    pub item: &'a str,
    pub held: &'a dyn HeldFacts,
    /// `block_transformer` entry that the stack names.
    pub transformer: Option<&'a Value>,
    /// Size in blocks of the painting variant that the stack names.
    pub painting: Option<(i32, i32)>,
    /// Main hand, with a shield in the other one: a tool leaves the click to the parry.
    pub shield_ready: bool,
    pub sneaking: bool,
    pub gliding: bool,
    /// The entity type of this spawn egg may appear at the world's difficulty.
    pub may_spawn: bool,
}

/// How the use ends for the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemAnswer {
    /// The arm swings.
    Swing,
    /// The click is used up without a swing.
    Quiet,
    /// The click stops there, nothing done.
    Fail,
    /// The item's use in the air comes next.
    Pass,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemEffect {
    /// The block of the cell becomes this state.
    SetBlock([i32; 3], u32),
    /// One unit of the stack is used, outside infinite materials.
    UseOne,
    /// One unit of the stack becomes this item (the game's filled-result rule).
    TurnOneInto(&'static str),
    /// Sound of a block, heard by the player from their own client.
    BlockSound(String, [i32; 3]),
    /// World event whose particles the player's own client shows.
    WorldEvent(i32, [i32; 3]),
    /// The compass follows the lodestone of this cell.
    FollowLodestone([i32; 3]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemOnBlockPrediction {
    pub answer: ItemAnswer,
    pub effects: Vec<ItemEffect>,
}

use ItemAnswer::{Fail, Pass, Quiet, Swing};
use ItemEffect::{BlockSound, FollowLodestone, SetBlock, TurnOneInto, UseOne, WorldEvent};

impl From<ItemAnswer> for ItemOnBlockPrediction {
    fn from(answer: ItemAnswer) -> Self {
        ItemOnBlockPrediction { answer, effects: Vec::new() }
    }
}

fn swing(effects: impl Into<Vec<ItemEffect>>) -> ItemOnBlockPrediction {
    ItemOnBlockPrediction { answer: Swing, effects: effects.into() }
}

/// Yes or no of a transformer, true when it says nothing; sent by a server, it is a number.
fn flag_of(v: &Value) -> bool {
    v.as_bool().or_else(|| v.as_i64().map(|n| n != 0)).unwrap_or(true)
}

/// An item put down: one unit used and a swing where it fits, a failure otherwise.
fn put_down(fits: bool) -> ItemOnBlockPrediction {
    if fits { swing([UseOne]) } else { Fail.into() }
}

impl PlacementPredictor {
    /// What the held item does to the clicked block; `None` for an item whose use on a block is
    /// not told here (a block to place, bone meal, a brush, fire, or nothing at all).
    pub fn item_on_block(
        &self,
        data: &VersionData,
        world: &(impl Surroundings + ?Sized),
        click: &ItemOnBlock,
    ) -> Option<ItemOnBlockPrediction> {
        let reader = ClientReader { world, table: self.table(), data, changed: Default::default() };
        reader.item_on_block(click)
    }

    /// State of a fire lit at `p`: soul fire on its blocks, else fire on the sides that burn.
    pub fn fire_at(&self, data: &VersionData, world: &(impl ClientWorld + ?Sized), p: [i32; 3]) -> u32 {
        ClientReader { world, table: self.table(), data, changed: Default::default() }.fire_state_at(p)
    }
}

impl<W: Surroundings + ?Sized> ClientReader<'_, W> {
    fn item_on_block(&self, c: &ItemOnBlock) -> Option<ItemOnBlockPrediction> {
        let s = self.get(c.pos);
        let v = self.view();
        let block = v.block(s);
        let clicked = self.state_name(s);
        let short = c.item.strip_prefix("minecraft:").unwrap_or(c.item);
        Some(match short {
            "honeycomb" => return self.wax(c, s),
            "potion" => {
                let mud = c.face != 0 && c.held.water() && self.tag("minecraft:convertible_to_mud", block);
                if !mud {
                    return Some(Pass.into());
                }
                let mud = v.default_state(self.table().block_id("minecraft:mud"));
                swing([TurnOneInto("minecraft:glass_bottle"), SetBlock(c.pos, mud)])
            }
            "shears" if self.climbing_tip(clicked) && v.get_int(s, PropKey::Age) != LAST_AGE => {
                let grown = v.set_int(s, PropKey::Age, LAST_AGE);
                swing([BlockSound("minecraft:block.growing_plant.crop".into(), c.pos), SetBlock(c.pos, grown)])
            }
            "compass" if clicked == "minecraft:lodestone" => swing([FollowLodestone(c.pos)]),
            "armor_stand" => put_down(self.stand_fits(c, s)),
            "end_crystal" => {
                let up = above(c.pos);
                let [x, y, z] = up.map(f64::from);
                let base = matches!(clicked, "minecraft:obsidian" | "minecraft:bedrock");
                let free = || v.is_air(self.get(up)) && !self.world.entity_in([x, y, z], [x + 1.0, y + 2.0, z + 1.0]);
                put_down(base && free())
            }
            "painting" | "item_frame" | "glow_item_frame" => self.hang(c, short == "painting"),
            _ if short.ends_with("minecart") => put_down(self.tag("minecraft:rails", block)),
            "cushion" => self.cushion(c, s),
            _ if short.ends_with("_cushion") => self.cushion(c, s),
            // The server counts them: the stack does not move here.
            _ if short.ends_with("_spawn_egg") => if c.may_spawn { Swing } else { Fail }.into(),
            "firework_rocket" => if c.gliding { Pass } else { Swing }.into(),
            "filled_map" if self.tag("minecraft:banners", block) => Swing.into(),
            "ender_eye" => {
                let empty = clicked == "minecraft:end_portal_frame" && !v.get_bool(s, PropKey::Eye);
                if empty { Swing } else { Pass }.into()
            }
            "debug_stick" => Swing.into(),
            "lead" => Pass.into(),
            _ => return self.transform(c, s),
        })
    }

    /// Climbing plant whose tip can still grow.
    fn climbing_tip(&self, name: &str) -> bool {
        matches!(
            name,
            "minecraft:kelp" | "minecraft:weeping_vines" | "minecraft:twisting_vines" | "minecraft:cave_vines"
        )
    }

    /// Axe, hoe, shovel, or whatever stack names a transformer.
    fn transform(&self, c: &ItemOnBlock, s: u32) -> Option<ItemOnBlockPrediction> {
        let transformer = c.transformer?;
        if c.shield_ready && !c.sneaking {
            return Some(Pass.into());
        }
        let Some((data, mut new)) = self.transformation(transformer, c.pos, Dir::from_index(usize::from(c.face)))
        else {
            return Some(Pass.into());
        };
        if flag_of(&data["update_from_neighbors"]) {
            for d in Dir::SHAPE_ORDER {
                let beside = rel(c.pos, d);
                new = self.client_shape(new, c.pos, d, beside, self.get(beside));
            }
        }
        let mut effects = Vec::new();
        // A tool wears out on the server only; anything that stacks is used up.
        if flag_of(&data["consume_on_use"]) && c.held.stacks() {
            effects.push(UseOne);
        }
        effects.push(SetBlock(c.pos, new));
        if let Some(sound) = transform_sound(&data["sound"]) {
            effects.push(BlockSound(sound.to_owned(), c.pos));
        }
        let particles = transform_particle_event(data["particle"].as_str());
        if particles != 0 {
            effects.push(WorldEvent(particles, c.pos));
            if data["transform_type"].as_str() == Some("copper_chest") && self.half_of_a_pair(s) {
                effects.push(WorldEvent(particles, self.connected_chest(c.pos, s)));
            }
        }
        Some(swing(effects))
    }

    fn half_of_a_pair(&self, chest: u32) -> bool {
        self.view().get(chest, PropKey::Type).is_some_and(|t| matches!(t, "left" | "right"))
    }

    /// Honeycomb: a block with a waxed version takes it, with its own properties. The sound of a
    /// double chest is played twice at the clicked half.
    fn wax(&self, c: &ItemOnBlock, s: u32) -> Option<ItemOnBlockPrediction> {
        let name = self.state_name(s).trim_start_matches("minecraft:");
        let props: Vec<_> = self.data().state_properties(s).map(|(k, x)| (k.to_owned(), x.to_owned())).collect();
        let Some(waxed) = self.named_state(&format!("minecraft:waxed_{name}"), &props) else {
            return Some(Pass.into());
        };
        let sound = || BlockSound("minecraft:item.honeycomb.wax_on".into(), c.pos);
        let mut effects = vec![UseOne, SetBlock(c.pos, waxed), WorldEvent(WAX_ON_EVENT, c.pos), sound()];
        if name.ends_with("chest") && self.half_of_a_pair(s) {
            effects.extend([WorldEvent(WAX_ON_EVENT, self.connected_chest(c.pos, s)), sound()]);
        }
        Some(swing(effects))
    }

    /// Cell an entity put down by its item goes to: the clicked block when it can be replaced,
    /// else the one against `face`.
    fn cell_of(&self, c: &ItemOnBlock, s: u32, face: Dir) -> P {
        if self.replaceable_by(s, c.item, true, face, false, c.sneaking) { c.pos } else { rel(c.pos, face) }
    }

    fn stand_fits(&self, c: &ItemOnBlock, s: u32) -> bool {
        if c.face == 0 {
            return false;
        }
        let cell = self.cell_of(c, s, Dir::from_index(usize::from(c.face)));
        let [x, y, z] = [f64::from(cell[0]) + 0.5, f64::from(cell[1]), f64::from(cell[2]) + 0.5];
        let b = Aabb { min: [x - 0.25, y, z - 0.25], max: [x + 0.25, y + f64::from(1.975f32), z + 0.25] };
        self.shapes_in(&b).is_empty() && !self.world.entity_in(b.min, b.max)
    }

    /// Collision shapes of the blocks that touch `b`.
    fn shapes_in(&self, b: &Aabb) -> Vec<Aabb> {
        // A shape may stand higher than its own cell (fence, wall).
        let around = Aabb { min: [b.min[0], b.min[1] - 1.0, b.min[2]], max: b.max };
        let mut out = Vec::new();
        for p in cells(&around) {
            let [x, y, z] = p.map(f64::from);
            let shape = self.data().shape(self.view().info(self.get(p)).collision);
            out.extend(
                shape.iter().map(|o| Aabb { min: o.min, max: o.max }.offset(x, y, z)).filter(|o| o.intersects(b)),
            );
        }
        out
    }

    /// A block or the world border is in the way of something hung in `b`.
    fn wall_in(&self, b: &Aabb) -> bool {
        let [west, east, north, south] = self.border_bounds();
        let inside = b.min[0] >= west && b.max[0] <= east && b.min[2] >= north && b.max[2] <= south;
        !inside || !self.shapes_in(b).is_empty()
    }

    /// Painting or frame: a failure on a face it cannot hang on, then the click is used up; the
    /// arm swings only when it holds. The painting drawn is the server's: a large one only holds
    /// where a single block one does.
    fn hang(&self, c: &ItemOnBlock, painting: bool) -> ItemOnBlockPrediction {
        let face = Dir::from_index(usize::from(c.face));
        let cell = rel(c.pos, face);
        let may = if painting { face.horizontal() } else { self.in_build_height(cell[1]) };
        if !may {
            return Fail.into();
        }
        let holds = if painting {
            [Some((1, 1)), c.painting].into_iter().flatten().all(|(w, h)| self.painting_holds(cell, face, w, h))
        } else {
            let v = self.view();
            let wall = self.get(rel(cell, face.opposite()));
            let holds = v.legacy_solid(wall)
                || (face.horizontal() && matches!(v.kind(wall), Kind::Repeater | Kind::Comparator));
            let b = frame_box(cell, face, false);
            holds && !self.wall_in(&b) && !self.world.hanging_in(b.min, b.max, &|_, d| d == c.face)
        };
        if holds { swing([UseOne]) } else { Quiet.into() }
    }

    fn painting_holds(&self, cell: P, face: Dir, w: i32, h: i32) -> bool {
        let v = self.view();
        let b = painting_box(cell, face, w, h);
        let back = face.step().map(|n| f64::from(n) * -0.5);
        let behind = b.offset(back[0], back[1], back[2]).deflate(1.0e-7);
        !self.wall_in(&b)
            && cells(&behind).all(|p| {
                let s = self.get(p);
                v.legacy_solid(s) || matches!(v.kind(s), Kind::Repeater | Kind::Comparator)
            })
            && !self.world.hanging_in(b.min, b.max, &|painting, d| painting || d == face as u8)
    }

    /// Cushion: on the top of what is touched, over something that holds it and not buried. The
    /// server counts it, and refuses one over another.
    fn cushion(&self, c: &ItemOnBlock, s: u32) -> ItemOnBlockPrediction {
        let (_, face, at) = self.cushion_hit(c.eye, c.pos, Dir::from_index(usize::from(c.face)), c.at);
        if face != Dir::Up {
            return Fail.into();
        }
        let cell = self.cell_of(c, s, face);
        let b = cushion_box([f64::from(cell[0]) + 0.5, at[1], f64::from(cell[2]) + 0.5]);
        let slice = low_slice(&b);
        let holds = self.anchor_below(&b)
            && !cells(&next_deflated(&b)).all(|p| self.world.suffocates(p))
            && !buried(&slice, &self.shapes_in(&slice));
        if holds { Swing } else { Fail }.into()
    }
}
