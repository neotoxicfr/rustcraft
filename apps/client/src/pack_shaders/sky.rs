//! Sky and light levels by the shaders of packs: the vertices, the order and the values of the game
//! (`docs/specs/sky.md`, `docs/specs/lighting.md` § 4). The levels go to an image of their own, copied by the card to where
//! our drawing reads them: a pack that only changes them leaves the rest of the frame as it is.

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::OnceLock;

use glam::{Mat4, Vec3};

use super::atlas::CELESTIALS;
use super::draws::{Draws, Layer, Sampling, Texture, Vertices};
use super::images::END_SKY;
use super::pipelines::{Family, PackShaders, Pencils};
use super::uniforms::{Block, Transforms};
use super::vertices::Vertex;
use crate::render::FrameEnv;
use crate::sky_mesh::{table_cos, table_sin};

const SKY: (Family, Layer) = (Family::Sky, Layer::Solid);
const LIGHT: (Family, Layer) = (Family::Light, Layer::Solid);

/// Sprites of the moon, by phase.
const PHASES: [&str; 8] = [
    "minecraft:moon/full_moon",
    "minecraft:moon/waning_gibbous",
    "minecraft:moon/third_quarter",
    "minecraft:moon/waning_crescent",
    "minecraft:moon/new_moon",
    "minecraft:moon/waxing_crescent",
    "minecraft:moon/first_quarter",
    "minecraft:moon/waxing_gibbous",
];

impl PackShaders {
    /// Records the sky seen under `view`, the rotation of the camera.
    pub fn record_sky(&mut self, view: Mat4, env: &FrameEnv) {
        let Some(mut pencils) = self.pencils(Family::Sky) else { return };
        pencils.draws.set(Block::Fog(Some(&env.fog)));
        let bodies = &env.bodies;
        if let Some((flash, pitch, yaw)) = bodies.end {
            pencils.end_sky(view);
            if flash > 1e-5 {
                let towards =
                    view * Mat4::from_rotation_y(rad(180.0 - yaw)) * Mat4::from_rotation_x(rad(-90.0 - pitch));
                pencils.body(towards, 60.0, [flash; 4], Body::Still("minecraft:end_flash"));
            }
        }
        if env.dome {
            let [r, g, b, _] = env.sky;
            pencils.disc(view, [r, g, b, 1.0], 16.0);
            pencils.sunrise(view, bodies.sunrise, rad(bodies.sun_deg));
            let around = view * Mat4::from_rotation_y(-FRAC_PI_2);
            let turned = |degrees| around * Mat4::from_rotation_x(rad(degrees));
            let seen = [1.0, 1.0, 1.0, 1.0 - bodies.rain];
            pencils.body(turned(bodies.sun_deg), 30.0, seen, Body::Still("minecraft:sun"));
            pencils.body(turned(bodies.moon_deg), 20.0, seen, Body::Moon(bodies.moon_phase.min(7)));
            let brightness = bodies.star_brightness;
            if brightness > 0.0 {
                pencils.moved(turned(bodies.star_deg), [brightness; 4]);
                pencils.draw(SKY, "stars", &[], Vertices::Own(stars()));
            }
        }
        if env.disc {
            pencils.disc(view * Mat4::from_translation(Vec3::new(0.0, 12.0, 0.0)), [0.0, 0.0, 0.0, 1.0], -16.0);
        }
    }

    /// Has the next frame draw the light levels; `false` if they are ours to compute.
    pub fn takes_light(&mut self, input: rc_env::LightmapInput) -> bool {
        self.light.as_mut().map(|light| light.due = Some(input)).is_some()
    }

    /// Records the image of the light levels, if a tick went by.
    pub fn record_light(&mut self) {
        let Some(input) = self.light.as_mut().and_then(|light| light.due.take()) else { return };
        let Some(mut pencils) = self.pencils(Family::Light) else { return };
        pencils.draws.set(Block::Lightmap(&input));
        pencils.draw(LIGHT, "lightmap", &[], Vertices::Numbered(3));
        self.light.as_mut().expect("just read").drawn = true;
    }

    /// Draws what [`PackShaders::record_light`] recorded, and copies it to where our drawing reads the light levels.
    pub fn encode_light(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        colors: Option<&wgpu::Buffer>,
    ) {
        let Some(light) = &mut self.light else { return };
        if std::mem::take(&mut light.drawn) {
            light.encode(&self.draws, encoder, texture, colors);
        }
    }
}

fn rad(degrees: f32) -> f32 {
    degrees * (PI / 180.0)
}

enum Body {
    /// Sprite.
    Still(&'static str),
    /// Phase.
    Moon(u32),
}

impl Pencils<'_> {
    pub(super) fn moved(&mut self, model_view: Mat4, color: [f32; 4]) {
        self.draws.set(Block::Transforms(Transforms { model_view, color, ..Default::default() }));
    }

    /// Disc of the sky, over the eyes or under them.
    fn disc(&mut self, view: Mat4, color: [f32; 4], height: f32) {
        self.moved(view, color);
        self.draw(SKY, "sky", &[], Vertices::Own(&disc(height)));
    }

    fn sunrise(&mut self, view: Mat4, color: [f32; 4], sun: f32) {
        let opacity = color[3];
        if opacity > 0.001 {
            let side = if table_sin(sun) < 0.0 { 180.0 } else { 0.0 };
            let turned = view * Mat4::from_rotation_x(FRAC_PI_2) * Mat4::from_rotation_z(rad(side + 90.0));
            self.moved(turned * Mat4::from_scale(Vec3::new(1.0, 1.0, opacity)), color);
            self.draw(SKY, "sunrise_sunset", &[], Vertices::Own(&sunrise()));
        }
    }

    fn body(&mut self, towards: Mat4, scale: f32, color: [f32; 4], body: Body) {
        let Some((atlas, view)) = self.atlases.and_then(|atlases| atlases.get(CELESTIALS)) else { return };
        let sampling = Sampling { mipmaps: atlas.levels > 0, ..Default::default() };
        let texture = Texture { name: "Sampler0", view, sampling };
        let place = Mat4::from_translation(Vec3::new(0.0, 100.0, 0.0));
        self.moved(towards * place * Mat4::from_scale(Vec3::new(scale, 1.0, scale)), color);
        let uv = |sprite| atlas.uv(atlas.sprite(sprite));
        match body {
            Body::Still(sprite) => {
                self.draw(SKY, "celestial", &[texture], Vertices::Own(&square(uv(sprite))));
            }
            // The eight phases are in one buffer, upside down.
            Body::Moon(phase) => {
                let [left, top, right, bottom] = uv(PHASES[phase as usize]);
                let moon = square([right, bottom, left, top]);
                self.draw(SKY, "celestial", &[texture], Vertices::From(phase * 4, &moon));
            }
        }
    }

    fn end_sky(&mut self, view: Mat4) {
        if let Some(texture) = self.images.file(END_SKY, "Sampler0") {
            self.moved(view, [1.0; 4]);
            self.draw(SKY, "end_sky", &[texture], Vertices::Own(&end_box()));
        }
    }
}

/// Fan around the vertical, `height` over the eyes: turned so that it is seen from them.
pub(super) fn disc(height: f32) -> [Vertex; 10] {
    std::array::from_fn(|i| {
        let around = |angle: f32| [height.signum() * 512.0 * table_cos(angle), height, 512.0 * table_sin(angle)];
        let position = if i == 0 { [0.0, height, 0.0] } else { around(rad(45.0 * i as f32 - 225.0)) };
        Vertex { position, ..Default::default() }
    })
}

/// Fan of the light of dawn and dusk, white, clear at its edge.
pub(super) fn sunrise() -> [Vertex; 18] {
    std::array::from_fn(|i| {
        if i == 0 {
            return Vertex { position: [0.0, 100.0, 0.0], color: [255; 4], ..Default::default() };
        }
        let angle = (i - 1) as f32 * (PI * 2.0) / 16.0;
        let (sin, cos) = (table_sin(angle), table_cos(angle));
        Vertex { position: [sin * 120.0, cos * 120.0, -cos * 40.0], color: [255, 255, 255, 0], ..Default::default() }
    })
}

/// Square of side 2 on the ground, with the edges of its image: left, top, right, bottom.
pub(super) fn square([left, top, right, bottom]: [f32; 4]) -> [Vertex; 4] {
    [(-1.0, -1.0, [left, top]), (1.0, -1.0, [right, top]), (1.0, 1.0, [right, bottom]), (-1.0, 1.0, [left, bottom])]
        .map(|(x, z, uv)| Vertex { position: [x, 0.0, z], uv, ..Default::default() })
}

/// Four corners a star.
pub(super) fn stars() -> &'static [Vertex] {
    static STARS: OnceLock<Vec<Vertex>> = OnceLock::new();
    STARS.get_or_init(|| {
        let triangles = crate::sky_mesh::stars();
        let corners = triangles.as_chunks::<6>().0.iter().flat_map(|star| [star[0], star[1], star[2], star[4]]);
        corners.map(|position| Vertex { position, ..Default::default() }).collect()
    })
}

/// The six faces of the box of the End, around the eyes.
pub(super) fn end_box() -> [Vertex; 24] {
    let faces = [
        Mat4::IDENTITY,
        Mat4::from_rotation_x(FRAC_PI_2),
        Mat4::from_rotation_x(-FRAC_PI_2),
        Mat4::from_rotation_x(PI),
        Mat4::from_rotation_z(FRAC_PI_2),
        Mat4::from_rotation_z(-FRAC_PI_2),
    ];
    std::array::from_fn(|i| {
        let (x, z) = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)][i % 4];
        let corner = Vec3::new(x * 200.0 - 100.0, -100.0, z * 200.0 - 100.0);
        let position = faces[i / 4].transform_point3(corner).to_array();
        Vertex { position, uv: [x * 16.0, z * 16.0], color: [40, 40, 40, 255], ..Default::default() }
    })
}

/// Levels of light on a side: of the blocks across, of the sky down.
const LEVELS: u32 = 16;
const ROW: u32 = LEVELS * 4;

/// Image of the light levels, white at first, that a program of the packs draws again on each tick. Kept like in the game:
/// what a program does not draw stays as it was.
pub(crate) struct LightImage {
    image: wgpu::Texture,
    /// Its rows, each where a copy of an image may start.
    rows: wgpu::Buffer,
    /// For the next frame.
    due: Option<rc_env::LightmapInput>,
    /// By this frame.
    drawn: bool,
}

impl LightImage {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> LightImage {
        use wgpu::util::DeviceExt;
        let desc = wgpu::TextureDescriptor {
            label: Some("light levels of a pack"),
            size: wgpu::Extent3d { width: LEVELS, height: LEVELS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let white = [255; (ROW * LEVELS) as usize];
        LightImage {
            image: device.create_texture_with_data(queue, &desc, Default::default(), &white),
            rows: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("light levels of a pack"),
                size: u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT * LEVELS),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            due: None,
            drawn: false,
        }
    }

    fn encode(
        &self,
        draws: &Draws,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        colors: Option<&wgpu::Buffer>,
    ) {
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("light levels of a pack"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.image.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            draws.replay(LIGHT.0, LIGHT.1, &mut pass);
        }
        let image = self.image.as_image_copy();
        encoder.copy_texture_to_texture(image, texture.as_image_copy(), self.image.size());
        let Some(colors) = colors else { return };
        let bytes_per_row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let layout =
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: None };
        encoder.copy_texture_to_buffer(
            image,
            wgpu::TexelCopyBufferInfo { buffer: &self.rows, layout },
            self.image.size(),
        );
        for row in 0..LEVELS {
            let (from, to) = (u64::from(row * bytes_per_row), u64::from(row * ROW));
            encoder.copy_buffer_to_buffer(&self.rows, from, colors, to, u64::from(ROW));
        }
    }
}
