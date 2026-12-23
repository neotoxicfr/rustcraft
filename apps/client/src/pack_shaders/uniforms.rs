//! Bytes of the uniform blocks that the passes of a screen effect read, laid out like the game does (std140).

use rc_pack_shaders::{FRAME_BLOCK, Uniform};

/// Values of the file of the effect, in their order.
pub(super) fn block(values: &[Uniform]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in values {
        let floats = |floats: &[f32]| floats.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let (align, value) = match value {
            Uniform::Int(i) => (4, i.to_le_bytes().to_vec()),
            Uniform::IVec3(v) => (16, v.iter().flat_map(|i| i.to_le_bytes()).collect()),
            Uniform::Float(f) => (4, floats(&[*f])),
            Uniform::Vec2(v) => (8, floats(v)),
            Uniform::Vec3(v) => (16, floats(v)),
            Uniform::Vec4(v) => (16, floats(v)),
            // Column after column.
            Uniform::Mat4(rows) => (16, floats(&std::array::from_fn::<f32, 16, _>(|i| rows[i % 4 * 4 + i / 4]))),
        };
        bytes.resize(bytes.len().next_multiple_of(align), 0);
        bytes.extend(value);
    }
    bytes
}

/// Sizes of the images of a pass: its output, then its inputs in the order of the file.
pub(super) fn sizes(images: impl IntoIterator<Item = (u32, u32)>) -> Vec<u8> {
    images.into_iter().flat_map(|(w, h)| [w as f32, h as f32]).flat_map(f32::to_le_bytes).collect()
}

/// Values of the frame, the same for every pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FrameValues {
    pub camera: [f64; 3],
    /// Option "Glint Strength".
    pub glint_strength: f32,
    /// Age of the world in ticks, and the part of the current one gone by.
    pub game_time: i64,
    pub partial_tick: f32,
    pub size: (u32, u32),
    /// Option "Menu Background Blur".
    pub menu_blur: i32,
    /// Option "Texture Filtering" on RGSS.
    pub rgss: bool,
    /// Directions of the two lights of what was drawn last.
    pub lights: [[f32; 3]; 2],
    /// While the world is drawn: colour, then the distances of its fog in the order of the block.
    pub fog: Option<[f32; 10]>,
}

impl FrameValues {
    /// Block `name`, one of those the game gives to every pass that declares them; `None`: it has none by that name.
    pub(super) fn block(&self, name: &str) -> Option<Vec<u8>> {
        Some(match name {
            FRAME_BLOCK => self.globals(),
            // Texels of the frame, from its bottom left corner; the depth goes from 1 at 0.1 to 0 at 1000.
            "Projection" => {
                let (w, h) = (self.size.0.max(1) as f32, self.size.1.max(1) as f32);
                let depth = 1.0 / (1000.0 - 0.1);
                let rows = [
                    [2.0 / w, 0.0, 0.0, -1.0],
                    [0.0, 2.0 / h, 0.0, -1.0],
                    [0.0, 0.0, depth, 1000.0 * depth],
                    [0.0, 0.0, 0.0, 1.0],
                ];
                block(&[Uniform::Mat4(std::array::from_fn(|i| rows[i / 4][i % 4]))])
            }
            // Once the world is drawn: no fog any more.
            "Fog" => {
                let none = std::array::from_fn(|i| if i < 4 { 0.0 } else { f32::MAX });
                self.fog.unwrap_or(none).iter().flat_map(|f| f.to_le_bytes()).collect()
            }
            "Lighting" => block(&self.lights.map(Uniform::Vec3)),
            _ => return None,
        })
    }

    fn globals(&self) -> Vec<u8> {
        let floor = self.camera.map(f64::floor);
        let day = ((self.game_time % 24000) as f32 + self.partial_tick) / 24000.0;
        block(&[
            Uniform::IVec3(floor.map(|c| c as i32)),
            Uniform::Float(self.glint_strength),
            Uniform::Vec3(std::array::from_fn(|i| (floor[i] - self.camera[i]) as f32)),
            Uniform::Float(day),
            Uniform::Vec2([self.size.0 as f32, self.size.1 as f32]),
            Uniform::Int(self.menu_blur),
            Uniform::Int(i32::from(self.rgss)),
        ])
    }
}

/// Hour of the world and fraction of its tick (`of_the_world`) as the programs of the packs read them: 0 on the screens
/// out of a world, whatever world was left before.
pub(crate) fn time_for_effects(of_the_world: (i64, f32), out_of_world: bool) -> (i64, f32) {
    if out_of_world { (0, 0.0) } else { of_the_world }
}
