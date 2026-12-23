//! Bytes of the uniform blocks that the passes of a screen effect read, laid out like the game does (std140).

use rc_pack_shaders::Uniform;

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
}

impl FrameValues {
    pub(super) const BYTES: usize = 48;

    pub(super) fn bytes(&self) -> Vec<u8> {
        let floor = self.camera.map(f64::floor);
        let day = ((self.game_time % 24000) as f32 + self.partial_tick) / 24000.0;
        let bytes = block(&[
            Uniform::IVec3(floor.map(|c| c as i32)),
            Uniform::Float(self.glint_strength),
            Uniform::Vec3(std::array::from_fn(|i| (floor[i] - self.camera[i]) as f32)),
            Uniform::Float(day),
            Uniform::Vec2([self.size.0 as f32, self.size.1 as f32]),
            Uniform::Int(self.menu_blur),
            Uniform::Int(i32::from(self.rgss)),
        ]);
        debug_assert_eq!(bytes.len(), Self::BYTES);
        bytes
    }
}
