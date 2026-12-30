//! Fullscreen overlays (`docs/specs/hand-camera.md` § 1.2, `docs/specs/hud.md` § 5.5):
//! screen effects drawn after the hand with its projection (block interior, water, fire), and
//! interface camera overlays right after the vignette (equipped item, powder snow,
//! portal, nausea). A single vertex buffer in clip coordinates, two pipelines
//! (translucent, additive), "misc" textures in an array, block textures shared with
//! the terrain (current animation frames).

use hashbrown::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};

use crate::render::upload::Uploader;
use crate::render::upload::per_frame::FrameBuffer;
use crate::small_layers::READ_BACK;

/// Side of the "misc" textures (all brought to this size).
const MISC: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 4],
    uv: [f32; 2],
    color: [f32; 4],
    tex: [u32; 2],
}

/// Overlay of the interface, in the game's order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiOverlay<'a> {
    /// Fullscreen `textures/<id>.png` texture (e.g. `minecraft:misc/pumpkinblur`), white
    /// with opacity `alpha`.
    Texture(&'a str, f32),
    /// Nausea (effects scale < 1): strength.
    Nausea(f32),
    /// Nether portal: portal block texture, opacity.
    Portal(f32),
    /// Spyglass: square mask (side min(W, H) × scale) centered, black bands around.
    Scope(f32),
}

/// Screen effects and overlays of a frame.
#[derive(Default)]
pub struct Frame<'a> {
    /// Hand field of view (degrees): projection of the screen effects.
    pub hud_fov: f32,
    /// Block that smothers the view: id of its state ("particle" texture of its model).
    pub block: Option<usize>,
    /// Underwater: RGBA color and texture offsets (yaw, pitch).
    pub water: Option<([f32; 4], f32, f32)>,
    /// On fire (first person).
    pub fire: bool,
    pub gui: Vec<GuiOverlay<'a>>,
}

pub struct Overlays {
    pipelines: [wgpu::RenderPipeline; 2],
    bind: wgpu::BindGroup,
    vertex_buffer: FrameBuffer,
    /// Vertices of the frame, kept from one frame to the next (no allocation per frame).
    vertices: Vec<Vertex>,
    /// Vertex ranges: screen effects, then interface overlays (pipeline, range).
    screen: std::ops::Range<u32>,
    gui: Vec<(usize, std::ops::Range<u32>)>,
    /// Layer and smoothing of the "misc" textures.
    misc: HashMap<String, (u32, bool)>,
    models: Arc<rc_assets::BlockModels>,
    /// "Particle" texture per state, resolved on first request.
    particle: HashMap<usize, Option<u32>>,
    fire: Option<u32>,
    portal: Option<u32>,
}

/// "Misc" textures loaded at startup: screen effects, overlays, and the overlays of the
/// game's equippable items.
pub(crate) fn misc_ids(data: &rc_data::VersionData) -> Vec<String> {
    let mut ids: Vec<String> = [
        "minecraft:misc/underwater",
        "minecraft:misc/powder_snow_outline",
        "minecraft:misc/nausea",
        "minecraft:misc/spyglass_scope",
    ]
    .map(str::to_owned)
    .into();
    for i in &data.items {
        if !i.equip_overlay.is_empty() && !ids.contains(&i.equip_overlay) {
            ids.push(i.equip_overlay.clone());
        }
    }
    ids
}

pub(crate) fn norm(id: &str) -> String {
    let (ns, path) = rc_assets::source::split_id(id);
    format!("{ns}:{path}")
}

/// Layer of a "misc" texture. The keys are normalized ids, and an id already written with its
/// namespace is its own normalized form: it is looked up as is, without building a string each
/// frame; only an id without namespace goes through [`norm`].
fn misc_entry<'a>(misc: &'a HashMap<String, (u32, bool)>, id: &str) -> Option<&'a (u32, bool)> {
    misc.get(id).or_else(|| if id.contains(':') { None } else { misc.get(&norm(id)) })
}

/// Where the image of the nausea goes on a screen of `w` by `h`: scale 2 to 1 around the center.
pub(crate) fn nausea_rect(strength: f32, (w, h): (f32, f32)) -> [f32; 4] {
    let k = 2.0 + (1.0 - 2.0) * strength;
    let (cx, cy) = (w / 2.0, h / 2.0);
    [cx - cx * k, cy - cy * k, cx + (w - cx) * k, cy + (h - cy) * k]
}

/// Where the mask of the spyglass goes on a screen of `w` by `h`, and the black bands around it, which may be empty.
pub(crate) fn scope_rects(scale: f32, (w, h): (f32, f32)) -> ([f32; 4], [[f32; 4]; 4]) {
    // Integer side floor(min(W, H) × scale), centered (the game's integer divisions).
    let (iw, ih) = (w as i32, h as i32);
    let side = iw.min(ih) as f32;
    let size = (side * (iw as f32 / side).min(ih as f32 / side) * scale).floor() as i32;
    let (left, top) = ((iw - size) / 2, (ih - size) / 2);
    let [left, top, right, bottom] = [left, top, left + size, top + size].map(|v| v as f32);
    let bands = [[0.0, bottom, w, h], [0.0, 0.0, w, top], [0.0, top, left, bottom], [right, top, w, bottom]];
    ([left, top, right, bottom], bands)
}

impl Overlays {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        blocks: (&wgpu::TextureView, &wgpu::TextureView),
        assets: Arc<rc_assets::Assets>,
        models: Arc<rc_assets::BlockModels>,
        data: Arc<rc_data::VersionData>,
    ) -> Self {
        // "Misc" textures brought to 256 × 256 nearest (the repeated water pattern stays
        // identical); `.mcmeta` `blur`: smoothed sampling.
        let ids = misc_ids(&data);
        let mut misc = HashMap::new();
        let mut pixels = Vec::new();
        for id in &ids {
            let (ns, path) = rc_assets::source::split_id(id);
            let file = format!("assets/{ns}/textures/{path}.png");
            // One read of the `.mcmeta` for the frame and the blur.
            let Some((img, meta)) = rc_assets::texture::load_still_with_meta(&assets, &file) else { continue };
            let blur = meta.and_then(|v| v.get("texture")?.get("blur")?.as_bool()).unwrap_or(false);
            misc.insert(norm(id), (misc.len() as u32, blur));
            pixels.extend_from_slice(&img.resized(MISC).rgba);
        }
        let layers = misc.len().max(1) as u32;
        pixels.resize((MISC * MISC * 4 * layers) as usize, 0);
        let misc_tex = wgpu::util::DeviceExt::create_texture_with_data(
            device,
            queue,
            &wgpu::TextureDescriptor {
                label: Some("overlays"),
                size: wgpu::Extent3d { width: MISC, height: MISC, depth_or_array_layers: layers },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &pixels,
        );
        let misc_view = misc_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("overlays"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let (nearest, linear) = (sampler(wgpu::FilterMode::Nearest), sampler(wgpu::FilterMode::Linear));
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlays"),
            entries: &[tex_entry(0), tex_entry(1), tex_entry(2), sampler_entry(3), sampler_entry(4)],
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlays"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&misc_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(blocks.0) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(blocks.1) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&nearest) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&linear) },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("overlays"),
            source: wgpu::ShaderSource::Wgsl(include_str!("overlays.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        // Translucent (src·α + dst·(1−α)) and additive (src + dst), no depth.
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let blends = [wgpu::BlendState::ALPHA_BLENDING, wgpu::BlendState { color: additive, alpha: additive }];
        let pipelines = blends.map(|blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("overlays"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2, 2 => Float32x4, 3 => Uint32x2],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        let tex_of = |name: &str| models.texture_names.iter().position(|n| n == name).map(|i| i as u32);
        let (fire, portal) = (tex_of("minecraft:block/fire_1"), tex_of("minecraft:block/nether_portal"));
        Overlays {
            pipelines,
            bind,
            // No floor on the capacity, like the buffer grown by hand before.
            vertex_buffer: FrameBuffer::new("overlays", wgpu::BufferUsages::VERTEX | READ_BACK, 0),
            vertices: Vec::new(),
            screen: 0..0,
            gui: Vec::new(),
            misc,
            models,
            particle: HashMap::new(),
            fire,
            portal,
        }
    }

    /// "Particle" texture of a state's model (that of the break particles), among the
    /// block textures.
    fn particle_texture(&mut self, state: usize) -> Option<u32> {
        if let Some(&t) = self.particle.get(&state) {
            return t;
        }
        let name = self.models.particle(u32::try_from(state).ok()?);
        let tex = name.and_then(|n| self.models.texture_names.iter().position(|x| x == n).map(|i| i as u32));
        self.particle.insert(state, tex);
        tex
    }

    /// Builds and sends the frame's vertices. `size` = window in pixels, `scale` = scale
    /// of the interface, `layer` = current layer of a block texture (animations included).
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        up: &mut Uploader,
        f: &Frame<'_>,
        size: (u32, u32),
        scale: u32,
        layer: impl Fn(u32) -> Option<u32>,
    ) {
        let mut v = std::mem::take(&mut self.vertices);
        v.clear();
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let block_src = |t: u32| layer(t).map(|l| if l & 0x8000 != 0 { [3, l & 0x7fff] } else { [2, l] });
        // Screen effects: hand view space (empty pose), z = −0.5.
        let proj = crate::render::perspective(f.hud_fov, w / h, 0.05, 1000.0);
        let mut quad3 = |pose: Mat4, x: [f32; 2], y: [f32; 2], uv: [[f32; 2]; 2], color: [f32; 4], tex: [u32; 2]| {
            // Corners (x0,y0) (x1,y0) (x1,y1) (x0,y1) with the UVs (u0,v0) (u1,v0) (u1,v1) (u0,v1).
            let corners = [
                (x[0], y[0], uv[0][0], uv[0][1]),
                (x[1], y[0], uv[1][0], uv[0][1]),
                (x[1], y[1], uv[1][0], uv[1][1]),
                (x[0], y[1], uv[0][0], uv[1][1]),
            ];
            let p = corners.map(|(x, y, u, vv)| Vertex {
                pos: (proj * pose * Vec4::new(x, y, -0.5, 1.0)).to_array(),
                uv: [u, vv],
                color,
                tex,
            });
            for i in [0, 1, 2, 2, 3, 0] {
                v.push(p[i]);
            }
        };
        if let Some(b) = f.block
            && let Some(src) = self.particle_texture(b).and_then(block_src)
        {
            // Block texture darkened (0x191919), horizontal mirror like the game.
            let c = 0x19 as f32 / 255.0;
            quad3(Mat4::IDENTITY, [-1.0, 1.0], [-1.0, 1.0], [[1.0, 1.0], [0.0, 0.0]], [c, c, c, 1.0], src);
        }
        if let Some((color, u, vo)) = f.water
            && let Some(&(l, _)) = self.misc.get("minecraft:misc/underwater")
        {
            // Four repeats, scrolling according to the rotation.
            quad3(Mat4::IDENTITY, [-1.0, 1.0], [-1.0, 1.0], [[u + 4.0, vo + 4.0], [u, vo]], color, [0, l]);
        }
        if f.fire
            && let Some(src) = self.fire.and_then(block_src)
        {
            let c = [1.0, 1.0, 1.0, 0xe5 as f32 / 255.0];
            for side in [1.0f32, -1.0] {
                let pose = Mat4::from_translation(Vec3::new(0.24 * side, -0.3, 0.0))
                    * Mat4::from_rotation_y(-side * std::f32::consts::PI / 18.0);
                quad3(pose, [-0.5, 0.5], [-0.5, 0.5], [[1.0, 1.0], [0.0, 0.0]], c, src);
            }
        }
        self.screen = 0..v.len() as u32;
        // Interface: rectangle (0, 0, W, H) in GUI units, projection 0..window/scale.
        let s = scale.max(1) as f32;
        let (gw, gh) = ((w / s).ceil(), (h / s).ceil());
        let to_clip = |x: f32, y: f32| [x * s / w * 2.0 - 1.0, 1.0 - y * s / h * 2.0, 0.0, 1.0];
        let mut ranges = std::mem::take(&mut self.gui);
        ranges.clear();
        let mut push_gui = |v: &mut Vec<Vertex>, pipeline: usize, r: [f32; 4], color: [f32; 4], tex: [u32; 2]| {
            let start = v.len() as u32;
            let corners =
                [(r[0], r[1], 0.0, 0.0), (r[2], r[1], 1.0, 0.0), (r[2], r[3], 1.0, 1.0), (r[0], r[3], 0.0, 1.0)];
            for i in [0, 1, 2, 2, 3, 0] {
                let (x, y, u, vv) = corners[i];
                v.push(Vertex { pos: to_clip(x, y), uv: [u, vv], color, tex });
            }
            let end = v.len() as u32;
            match ranges.last_mut() {
                Some((p, range)) if *p == pipeline => range.end = end,
                _ => ranges.push((pipeline, start..end)),
            }
        };
        for o in &f.gui {
            match *o {
                GuiOverlay::Texture(id, alpha) => {
                    if let Some(&(l, blur)) = misc_entry(&self.misc, id) {
                        push_gui(&mut v, 0, [0.0, 0.0, gw, gh], [1.0, 1.0, 1.0, alpha], [u32::from(blur), l]);
                    }
                }
                GuiOverlay::Portal(alpha) => {
                    if let Some(src) = self.portal.and_then(block_src) {
                        push_gui(&mut v, 0, [0.0, 0.0, gw, gh], [1.0, 1.0, 1.0, alpha], src);
                    }
                }
                GuiOverlay::Nausea(strength) => {
                    let Some(&(l, blur)) = self.misc.get("minecraft:misc/nausea") else { continue };
                    let c = [0.2 * strength, 0.4 * strength, 0.2 * strength, 1.0];
                    push_gui(&mut v, 1, nausea_rect(strength, (gw, gh)), c, [u32::from(blur), l]);
                }
                GuiOverlay::Scope(scale) => {
                    let Some(&(l, blur)) = self.misc.get("minecraft:misc/spyglass_scope") else { continue };
                    let (scope, bands) = scope_rects(scale, (gw, gh));
                    push_gui(&mut v, 0, scope, [1.0; 4], [u32::from(blur), l]);
                    let black = [0.0, 0.0, 0.0, 1.0];
                    for r in bands {
                        if r[2] > r[0] && r[3] > r[1] {
                            push_gui(&mut v, 0, r, black, [4, 0]);
                        }
                    }
                }
            }
        }
        self.gui = ranges;
        // Through the uploader: its transit ring under `RUSTCRAFT_OPT_FRAME_WRITES_RING`, instead
        // of a staging buffer made and dropped by the queue.
        self.vertex_buffer.write(up, queue, bytemuck::cast_slice(&v));
        self.vertices = v;
    }

    /// Screen effects (after the hand).
    pub fn draw_screen(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.screen.is_empty() {
            return;
        }
        let Some(vb) = self.vertex_buffer.buffer() else { return };
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_pipeline(&self.pipelines[0]);
        pass.draw(self.screen.clone(), 0..1);
    }

    /// Camera overlays (after the vignette, under the crosshair).
    pub fn draw_gui(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.gui.is_empty() {
            return;
        }
        let Some(vb) = self.vertex_buffer.buffer() else { return };
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        for (p, r) in &self.gui {
            pass.set_pipeline(&self.pipelines[*p]);
            pass.draw(r.clone(), 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The per-frame lookup of a fullscreen texture finds the same layer as the old normalized key,
    /// whether the id carries its namespace (looked up as is) or not (normalized first).
    #[test]
    fn misc_lookup_matches_the_normalized_key() {
        let mut misc = HashMap::new();
        misc.insert(norm("misc/pumpkinblur"), (3, true));
        misc.insert(norm("minecraft:misc/powder_snow_outline"), (1, false));
        for id in ["misc/pumpkinblur", "minecraft:misc/pumpkinblur", "minecraft:misc/powder_snow_outline", "misc/x"] {
            assert_eq!(misc_entry(&misc, id), misc.get(&norm(id)), "{id}");
        }
        assert_eq!(misc_entry(&misc, "misc/pumpkinblur"), Some(&(3, true)));
        assert_eq!(misc_entry(&misc, "other:misc/pumpkinblur"), None);
    }
}
