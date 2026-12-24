//! Moving blocks: pushed by a piston, piston heads, falling, transient. The game draws them as a
//! block of terrain alone in a world of air, not as an entity model: the model picked by the
//! position seed, the model offset, the biome tint and the light of a reference cell, the
//! directional shading of the dimension, and the light smoothed over each face when smooth
//! lighting applies. One instance per face: its colour carries the shading and the tint, its
//! rectangle the light of its four corners (`LIGHT_CORNERS`, `entity.wgsl`).
//!
//! The faces of a block (light, shading, tint) only change with the light around it, while it is
//! drawn many frames in a row: `MOVING_BLOCK_FACES_KEPT` keeps them, and compares the light it read once
//! the world has been written to. The order of blending faces follows the camera, every frame; each
//! is a draw of its own, so those that turn their back on the camera, which the pipeline would drop,
//! are not sent.

use std::sync::Arc;

use super::super::draw_order::far_to_near_key;
use super::super::{LIGHT_CORNERS, LIGHT_FLAT, PASS_CUTOUT_CULL, PASS_ITEM_TRANSLUCENT, PASS_SOLID, SRC_BLOCK_CENTER};
use super::*;
use rc_assets::bake::Layer;
use rc_mesh::light::{QuadGeom, info, info_of, lone_quad_light};

/// What moving blocks share with the terrain: shading per direction of the dimension, "smooth
/// lighting" and "see-through leaves" options.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TerrainLook {
    pub shade: [f32; 6],
    pub smooth: bool,
    pub cutout_leaves: bool,
}

impl Default for TerrainLook {
    fn default() -> Self {
        TerrainLook { shade: rc_mesh::wire::SHADE_DEFAULT, smooth: true, cutout_leaves: true }
    }
}

/// A moving block of the frame.
pub(in crate::entity_render) struct MovingBlock {
    pub state: u32,
    /// Matrix of its cube (0 to 1), model offset excluded.
    pub pose: Mat4,
    /// Reference cell: light, tint, model offset.
    pub cell: [i32; 3],
    /// Cell whose position picks the model among the variants.
    pub seed_cell: [i32; 3],
}

/// Baked faces of moving blocks.
#[derive(Default)]
pub(in crate::entity_render) struct MovingFaces {
    /// First vertex, in the object mesh buffer, of each face drawn so far.
    first: HashMap<u32, u32>,
    /// First vertices of those without a hole in their image, for the shaders of the packs.
    pub solid: hashbrown::HashSet<u32>,
    /// Faces of the block being drawn.
    picked: Vec<u32>,
    /// Faces of the blocks drawn lately, by state, reference cell and seed cell.
    kept: HashMap<MovingKey, KeptFaces>,
    /// Look the kept faces were made with.
    kept_look: TerrainLook,
    frame: u32,
}

type MovingKey = (u32, [i32; 3], [i32; 3]);

/// Faces of a moving block without its pose, valid as long as what they were made from is the same.
struct KeptFaces {
    cells: [Option<(u8, u8)>; 27],
    /// Write epoch of the world when the light was last compared.
    epoch: Option<u64>,
    tint: BlockTint,
    pass: usize,
    src: u8,
    faces: Vec<KeptFace>,
    /// Frame of the last use.
    seen: u32,
}

struct KeptFace {
    first: u32,
    rect: [f32; 4],
    color: u32,
    light: u32,
    centre: Vec3,
    normal: Vec3,
    /// Rank among the faces of the model, between two blending faces as far.
    rank: u32,
    /// Distance key of the frame, for a block that blends.
    far: u64,
}

/// Bound of the kept blocks: once full, a new one is drawn without being kept.
const MAX_KEPT_BLOCKS: usize = 4096;

/// Frames after which the faces of a block no longer drawn are dropped.
const FACES_KEPT_FRAMES: u32 = 64;

impl MovingFaces {
    /// New frame: the faces of the blocks that stopped are dropped.
    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        if self.frame.is_multiple_of(FACES_KEPT_FRAMES) {
            let now = self.frame;
            self.kept.retain(|_, k| now.wrapping_sub(k.seen) < FACES_KEPT_FRAMES);
        }
    }

    /// Blocks whose faces are kept (proofs only).
    #[cfg(test)]
    pub fn kept_count(&self) -> usize {
        self.kept.len()
    }
}

/// Raw light around a cell, each cell read once.
struct NearLight<'a> {
    centre: [i32; 3],
    read: &'a dyn Fn(i32, i32, i32) -> (u8, u8),
    cells: [Option<(u8, u8)>; 27],
}

impl NearLight<'_> {
    fn at(&mut self, p: [i32; 3]) -> (u8, u8) {
        let step = |i: usize| (p[i] - self.centre[i] + 1) as usize;
        let read = self.read;
        *self.cells[step(0) + step(1) * 3 + step(2) * 9].get_or_insert_with(|| read(p[0], p[1], p[2]))
    }
}

fn face_centre(quad: &rc_assets::bake::BakedQuad) -> Vec3 {
    quad.pos.iter().map(|&p| Vec3::from(p)).sum::<Vec3>() / 4.0
}

/// Key sorting the centre of a face of the block under `pose` from the farthest to the nearest.
fn far_key(pose: &Mat4, centre: Vec3, eye: Vec3) -> u64 {
    far_to_near_key(f64::from(pose.transform_point3(centre).distance_squared(eye)))
}

pub(in crate::entity_render) fn face_normal(quad: &rc_assets::bake::BakedQuad) -> Vec3 {
    let [a, b, c, d] = quad.pos.map(Vec3::from);
    (c - a).cross(d - b).normalize_or_zero()
}

/// How far behind the plane of a face the camera must be for the face to be left out: the bobbing of
/// the view moves the camera a little without `eye` knowing.
const BEHIND: f32 = 0.5;

/// Whether a face of the block under `pose`, which only moves it, turns its back on the camera.
fn turned_away(pose: &Mat4, centre: Vec3, normal: Vec3, eye: Vec3) -> bool {
    (eye - pose.transform_point3(centre)).dot(normal) < -BEHIND
}

impl EntityRenderer {
    /// Places a moving block; `light`: raw light (block, sky) of a cell; `biome_colours`: tints of
    /// the reference cell, read only if the state takes one.
    pub(in crate::entity_render) fn push_moving_block(
        &mut self,
        b: &MovingBlock,
        light: &dyn Fn(i32, i32, i32) -> (u8, u8),
        biome_colours: impl Fn() -> [u32; 4],
    ) -> bool {
        if self.opt.moving_block_faces_kept && self.push_kept_moving_block(b, light, &biome_colours) {
            return true;
        }
        let Some(models) = self.objects.blocks.clone() else { return false };
        let Some((seed_offset, own)) = self.source.state(b.state).map(|s| (s.seed_offset(), info_of(s))) else {
            return false;
        };
        let mut faces = std::mem::take(&mut self.objects.moving_faces.picked);
        models.select(b.state, seed_offset, b.seed_cell, &mut faces);
        if let Some(&first) = faces.first() {
            let tint = self.world_tint(&[b.state], biome_colours);
            let pose = b.pose * Mat4::from_translation(crate::crack::model_offset(&self.source, b.state, b.cell));
            let smooth = self.terrain_look.smooth && own & info::EMISSION == 0 && models.quads[first as usize].ao;
            // One face that blends sends the whole block to the translucent phase, like the game.
            let translucent = faces.iter().any(|&q| models.quads[q as usize].layer == Layer::Translucent);
            let ranks = if translucent { faces.clone() } else { Vec::new() };
            let (pass, src) = if translucent {
                self.sort_faces_far_to_near(&models, &pose, &mut faces);
                (PASS_ITEM_TRANSLUCENT, 1 | SRC_BLOCK_CENTER)
            } else if !self.terrain_look.cutout_leaves && self.is_leaves(b.state) {
                (PASS_SOLID, 1)
            } else {
                (PASS_CUTOUT_CULL, 1)
            };
            let base = self.mats.len() as u32;
            self.mats.push(PartMat::new(&pose));
            // The programs of a pack may move the corners: they get every face.
            let backs_dropped = translucent && !self.entities_handed_over();
            let mut near = NearLight { centre: b.cell, read: light, cells: [None; 27] };
            let mut made = Vec::with_capacity(faces.len());
            let block_tint = tint;
            for &q in &faces {
                let quad = &models.quads[q as usize];
                let geom =
                    QuadGeom { pos: &quad.pos, dir: quad.dir, cull: quad.cull, emission: quad.emission, tab: None };
                let corners = lone_quad_light(&mut |p| near.at(p), b.cell, own, &geom, smooth);
                // Same darkening on the four corners: only the block itself can darken the face.
                let tint = self.block_tint(b.state, quad.tint, tint) & 0xff_ffff;
                let shade = self.terrain_look.shade[quad.shade_dir as usize];
                let color = argb_to_instance_rgba(rc_mesh::blocks::vertex_color(corners[0].1, shade, tint));
                let first = self.moving_face_vertices(q, quad);
                let rect = corners.map(|(light, _)| f32::from(light));
                let light = u32::from(corners[0].0) | LIGHT_FLAT | LIGHT_CORNERS;
                let (centre, normal) = (face_centre(quad), face_normal(quad));
                if !(backs_dropped && turned_away(&pose, centre, normal, self.eye)) {
                    let inst = Instance { base, rect, color, light, overlay: NEUTRAL };
                    self.instances[pass].push((src, first, 6, inst));
                }
                let rank = ranks.iter().position(|&r| r == q).unwrap_or_default() as u32;
                made.push(KeptFace { first, rect, color, light, centre, normal, rank, far: 0 });
            }
            let moving = &mut self.objects.moving_faces;
            if self.opt.moving_block_faces_kept && moving.kept.len() < MAX_KEPT_BLOCKS {
                let (cells, seen) = (near.cells, moving.frame);
                let epoch = self.world_epoch;
                let kept = KeptFaces { cells, epoch, tint: block_tint, pass, src, faces: made, seen };
                moving.kept.insert((b.state, b.cell, b.seed_cell), kept);
            }
        }
        let drawn = !faces.is_empty();
        self.objects.moving_faces.picked = faces;
        drawn
    }

    /// [`Self::push_moving_block`] from the kept faces; `false`: none, or the light or the tint changed.
    fn push_kept_moving_block(
        &mut self,
        b: &MovingBlock,
        light: &dyn Fn(i32, i32, i32) -> (u8, u8),
        biome_colours: &impl Fn() -> [u32; 4],
    ) -> bool {
        let key = (b.state, b.cell, b.seed_cell);
        let moving = &mut self.objects.moving_faces;
        if moving.kept_look != self.terrain_look {
            moving.kept.clear();
            moving.kept_look = self.terrain_look;
        }
        if !moving.kept.contains_key(&key) {
            return false;
        }
        let tint = self.world_tint(&[b.state], biome_colours);
        let backs_dropped = !self.entities_handed_over();
        let moving = &mut self.objects.moving_faces;
        let Some(kept) = moving.kept.get_mut(&key) else { return false };
        let same_light = |(i, was): (usize, &Option<(u8, u8)>)| {
            let i = i as i32;
            was.is_none_or(|was| {
                light(b.cell[0] + i % 3 - 1, b.cell[1] + i / 3 % 3 - 1, b.cell[2] + i / 9 - 1) == was
            })
        };
        let untouched = self.world_epoch.is_some() && kept.epoch == self.world_epoch;
        if kept.tint != tint || !(untouched || kept.cells.iter().enumerate().all(same_light)) {
            moving.kept.remove(&key);
            return false;
        }
        kept.seen = moving.frame;
        kept.epoch = self.world_epoch;
        let base = self.mats.len() as u32;
        let offset = crate::crack::model_offset(&self.source, b.state, b.cell);
        let pose = b.pose * Mat4::from_translation(offset);
        self.mats.push(PartMat::new(&pose));
        if kept.pass == PASS_ITEM_TRANSLUCENT {
            for f in &mut kept.faces {
                f.far = far_key(&pose, f.centre, self.eye);
            }
            kept.faces.sort_unstable_by_key(|f| (f.far, f.rank));
        }
        let (src, eye) = (kept.src, self.eye);
        let backs_dropped = backs_dropped && kept.pass == PASS_ITEM_TRANSLUCENT;
        let sent = kept.faces.iter().filter(|f| !(backs_dropped && turned_away(&pose, f.centre, f.normal, eye)));
        self.instances[kept.pass].extend(sent.map(|&KeptFace { first, rect, color, light, .. }| {
            (src, first, 6, Instance { base, rect, color, light, overlay: NEUTRAL })
        }));
        true
    }

    fn is_leaves(&self, state: u32) -> bool {
        self.source.block_of(state).is_some_and(|b| b.name.ends_with("leaves"))
    }

    /// Blending faces from the farthest to the nearest, by their centre.
    fn sort_faces_far_to_near(&self, models: &Arc<rc_assets::BlockModels>, pose: &Mat4, faces: &mut [u32]) {
        faces.sort_by_cached_key(|&q| far_key(pose, face_centre(&models.quads[q as usize]), self.eye));
    }

    /// First of the six vertices of face `q` in the object mesh buffer, baked at its first use;
    /// `part` numbers the corner.
    fn moving_face_vertices(&mut self, q: u32, quad: &rc_assets::bake::BakedQuad) -> u32 {
        if let Some(&first) = self.objects.moving_faces.first.get(&q) {
            return first;
        }
        let rect = self.atlas.rect(&format!("#block/{}", quad.texture)).unwrap_or([0.0; 4]);
        let first = self.item_verts.len() as u32;
        for k in [0, 1, 2, 0, 2, 3] {
            self.item_verts.push(StaticVertex {
                pos: quad.pos[k].map(|c| c * 16.0),
                uv: [rect[0] + quad.uv[k][0] * rect[2], rect[1] + quad.uv[k][1] * rect[3]],
                normal: quad.dir.normal(),
                part: k as u32,
            });
        }
        self.item_dirty = true;
        self.objects.moving_faces.first.insert(q, first);
        if quad.layer == Layer::Solid {
            self.objects.moving_faces.solid.insert(first);
        }
        first
    }
}
