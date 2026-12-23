//! Transient blocks (`docs/specs/miscellaneous.md` § 5.5): drawn like a falling block,
//! at their position, until the meshing of their section takes them over.

use glam::{Mat4, Vec3};

use super::EntityRenderer;
use super::objects::MovingBlock;

impl EntityRenderer {
    /// After `prepare` and the block entities: `(position, state)` blocks as world instances,
    /// lit and tinted (`biome_tints`, read only for a biome-tinted state) at their position.
    pub fn push_transient(
        &mut self,
        blocks: impl Iterator<Item = ([i32; 3], u32)>,
        origin: [i32; 2],
        light: &dyn Fn(i32, i32, i32) -> (u8, u8),
        biome_tints: &dyn Fn(i32, i32, i32) -> [u32; 4],
    ) {
        let mut any = false;
        for (p, state) in blocks {
            let corner = Vec3::new((p[0] - origin[0]) as f32, p[1] as f32, (p[2] - origin[1]) as f32);
            let block = MovingBlock { state, pose: Mat4::from_translation(corner), cell: p, seed_cell: p };
            any |= self.push_moving_block(&block, light, || biome_tints(p[0], p[1], p[2]));
        }
        if any {
            self.hand_from = std::array::from_fn(|i| self.instances[i].len());
        }
    }
}
