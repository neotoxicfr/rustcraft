//! Moving blocks: pushed by a piston, piston heads, falling, transient. The game draws them as a
//! block of terrain alone in a world of air, not as an entity model: the model picked by the
//! position seed, the model offset, the biome tint and the light of a reference cell, the
//! directional shading of the dimension, and the light smoothed over each face when smooth
//! lighting applies. One instance per face: its colour carries the shading and the tint, its
//! rectangle the light of its four corners (`LIGHT_CORNERS`, `entity.wgsl`).

use std::sync::Arc;

use super::super::draw_order::far_to_near_key;
use super::super::{LIGHT_CORNERS, LIGHT_FLAT, PASS_CUTOUT_CULL, PASS_ITEM_TRANSLUCENT, PASS_SOLID, SRC_BLOCK_CENTER};
use super::*;
use rc_assets::bake::Layer;
use rc_mesh::light::{QuadGeom, info, info_of, lone_quad_light};

/// What moving blocks share with the terrain: shading per direction of the dimension, "smooth
/// lighting" and "see-through leaves" options.
#[derive(Clone, Copy)]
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

impl EntityRenderer {
    /// Places a moving block; `light`: raw light (block, sky) of a cell; `biome_colours`: tints of
    /// the reference cell, read only if the state takes one.
    pub(in crate::entity_render) fn push_moving_block(
        &mut self,
        b: &MovingBlock,
        light: &dyn Fn(i32, i32, i32) -> (u8, u8),
        biome_colours: impl FnOnce() -> [u32; 4],
    ) -> bool {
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
            let mut near = NearLight { centre: b.cell, read: light, cells: [None; 27] };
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
                self.instances[pass].push((src, first, 6, Instance { base, rect, color, light, overlay: NEUTRAL }));
            }
        }
        let drawn = !faces.is_empty();
        self.objects.moving_faces.picked = faces;
        drawn
    }

    fn is_leaves(&self, state: u32) -> bool {
        self.source.block_of(state).is_some_and(|b| b.name.ends_with("leaves"))
    }

    /// Blending faces from the farthest to the nearest, by their centre.
    fn sort_faces_far_to_near(&self, models: &Arc<rc_assets::BlockModels>, pose: &Mat4, faces: &mut [u32]) {
        faces.sort_by_cached_key(|&q| {
            let centre = models.quads[q as usize].pos.iter().map(|&p| Vec3::from(p)).sum::<Vec3>() / 4.0;
            far_to_near_key(f64::from(pose.transform_point3(centre).distance_squared(self.eye)))
        });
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
