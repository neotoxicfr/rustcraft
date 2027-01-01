//! What the game draws in an image of its own, first, then shows on the screen like the icon of an item: the models, the
//! pie chart of the profiler, the banner of the loom. Ours go straight to the screen, cut where that image ends. Where the
//! shapes go to the shaders of the packs, they are drawn aside too, and what the packs draw is the image.

use glam::{Mat4, Vec3};

use super::{Blend, Gui, Vertex};
use crate::pack_shaders::draws::{Draws, Layer, Vertices};
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::uniforms::{Block, Transforms};
use crate::pack_shaders::vertices;
use crate::render::DEPTH_CLEAR;

/// The game has one image for each: a frame never shows two of a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aside {
    Models,
    PieChart,
    Banner,
}

/// Slice of the pie chart, in units from its centre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slice {
    /// The centre, then the rim.
    pub fan: Vec<[f32; 2]>,
    /// Thickness under the front of the rim: four corners a piece.
    pub edge: Vec<[f32; 2]>,
    /// ARGB, of the slice and of its edge.
    pub colors: [u32; 2],
}

/// Where the slices are recorded for the programs of the packs.
const SLICES: (Family, Layer) = (Family::Interface, Layer::Solid);

/// Something that the frame shows through an image.
#[derive(Debug, Default)]
struct Shown {
    /// Left, top, width and height in units of the interface, whatever scale its place on the screen has.
    place: [i32; 4],
    /// Shapes of ours, from the corner of the image; then the ranks of their layer and of their range. None: the models,
    /// which only the frame can draw.
    shapes: Vec<Vertex>,
    layer: Option<usize>,
    range: Option<usize>,
    slices: Vec<Slice>,
}

struct Image {
    size: (u32, u32),
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

/// By rank of [`Aside`].
#[derive(Default)]
pub(super) struct Asides {
    shown: [Option<Shown>; 3],
    images: [Option<Image>; 3],
    /// The slices of the frame go to the packs.
    slices_of_packs: bool,
}

impl Gui {
    /// [`Gui::models_here`], for models that the game draws in an image of this place: nothing of them shows past its edges.
    pub fn models_in(&mut self, place: [f32; 4]) {
        self.models_here();
        let [x0, y0, x1, y1] = place;
        self.model_box = Some(match self.clip {
            Some([left, top, right, bottom]) => [x0.max(left), y0.max(top), x1.min(right), y1.min(bottom)],
            None => place,
        });
        if self.records_game_faces() {
            self.show(Aside::Models, place, Shown::default());
        }
    }

    /// Shapes that the game draws in an image of this place, which `draw` does not leave.
    pub fn draw_aside(&mut self, kind: Aside, place: [f32; 4], draw: impl FnOnce(&mut Gui)) {
        if !self.records_game_faces() {
            return draw(self);
        }
        let packs = self.packs.take();
        let (pose, clip) = (std::mem::replace(&mut self.pose, 1.0), self.clip.take());
        self.push_layer(Blend::Normal);
        draw(self);
        let mut shapes = self.layers.pop().map(|(_, shapes, _)| shapes).unwrap_or_default();
        (self.packs, self.pose, self.clip) = (packs, pose, clip);
        shapes.iter_mut().for_each(|vertex| vertex.pos = [vertex.pos[0] - place[0], vertex.pos[1] - place[1]]);
        self.show(kind, place, Shown { shapes, ..Default::default() });
    }

    /// The same for the pie chart, whose slices have programs of their own in the game.
    pub fn draw_pie_aside(&mut self, place: [f32; 4], slices: Vec<Slice>, draw: impl FnOnce(&mut Gui, &[Slice])) {
        self.draw_aside(Aside::PieChart, place, |gui| draw(gui, &slices));
        let shown = self.packs.as_mut().and_then(|packs| packs.asides.shown[Aside::PieChart as usize].as_mut());
        if let Some(shown) = shown {
            shown.slices = slices;
        }
    }

    fn show(&mut self, kind: Aside, [x0, y0, x1, y1]: [f32; 4], shown: Shown) {
        let place = [x0, y0, x1 - x0, y1 - y0].map(|v| v as i32);
        if let Some(packs) = self.packs.as_mut().filter(|_| place[2] > 0 && place[3] > 0) {
            packs.asides.shown[kind as usize] = Some(Shown { place, ..shown });
            self.game_aside(kind, [x0, y0, x1, y1]);
        }
    }

    /// Size of the image that the models of the frame are drawn in; `None`: they go straight to the screen.
    pub fn size_of_models(&self, device: &wgpu::Device) -> Option<(u32, u32)> {
        let shown = self.packs.as_ref()?.asides.shown[Aside::Models as usize].as_ref()?;
        Some(shown.size(device, self.scale))
    }

    /// Draws the models with `draw`, up to the edges of their place.
    pub(super) fn cut_models(&self, pass: &mut wgpu::RenderPass<'_>, draw: impl FnOnce(&mut wgpu::RenderPass<'_>)) {
        let Some(place) = self.model_box else { return draw(pass) };
        let scale = self.scale as f32;
        let window = self.proj.map(|size| (size * scale).round());
        let along = |low: f32, high: f32, size: f32| {
            let [low, high] = [low, high].map(|v| (v * scale).round().clamp(0.0, size) as u32);
            (low, high.saturating_sub(low))
        };
        let ((x, w), (y, h)) = (along(place[0], place[2], window[0]), along(place[1], place[3], window[1]));
        if w > 0 && h > 0 {
            pass.set_scissor_rect(x, y, w, h);
            draw(pass);
            pass.set_scissor_rect(0, 0, window[0] as u32, window[1] as u32);
        }
    }

    /// Draws the images of the frame: once its faces are recorded, before the passes that show them. `models` draws the
    /// models where they are on the screen.
    pub fn encode_asides(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        draws: Option<&Draws>,
        models: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) {
        let Some(asides) = self.packs.as_ref().map(|packs| &packs.asides) else { return };
        let mut models = Some(models);
        let scale = self.scale as f32;
        let [width, height] = self.proj.map(|size| size * scale);
        for (kind, (shown, image)) in asides.shown.iter().zip(&asides.images).enumerate() {
            let (Some(shown), Some(image)) = (shown, image) else { continue };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("drawn aside for the interface"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &image.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &image.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if kind == Aside::Models as usize {
                // Their camera sees the whole screen: the image is a window on it.
                let [left, top] = [shown.place[0], shown.place[1]].map(|v| v as f32 * scale);
                pass.set_viewport(-left, -top, width, height, 0.0, 1.0);
                if let Some(models) = models.take() {
                    models(&mut pass);
                }
            } else if kind == Aside::PieChart as usize
                && asides.slices_of_packs
                && let Some(draws) = draws
            {
                draws.replay(SLICES.0, SLICES.1, &mut pass);
            } else if let Some((blend, range)) = shown.range.and_then(|rank| self.ranges.get(rank))
                && let Some((buffer, _)) = &self.vb
            {
                pass.set_viewport(0.0, 0.0, width, height, 0.0, 1.0);
                self.bind_frame(&mut pass, buffer);
                self.draw_range(&mut pass, *blend, range.clone());
            }
        }
    }
}

impl Shown {
    /// Of its image.
    fn size(&self, device: &wgpu::Device, scale: u32) -> (u32, u32) {
        let largest = device.limits().max_texture_dimension_2d;
        let size = |units: i32| (units as u32 * scale).min(largest);
        (size(self.place[2]), size(self.place[3]))
    }
}

impl Asides {
    /// Forgets the frame before.
    pub(super) fn begin(&mut self) {
        self.shown = Default::default();
    }

    pub(super) fn shows(&self, kind: Aside) -> bool {
        self.shown[kind as usize].is_some()
    }

    pub(super) fn view(&self, kind: Aside) -> Option<&wgpu::TextureView> {
        self.images[kind as usize].as_ref().map(|image| &image.color)
    }

    /// Puts the shapes in layers after those of the screen, to go to the card with them.
    pub(super) fn append(&mut self, layers: &mut Vec<(Blend, Vec<Vertex>, Vec<Vertex>)>) {
        for shown in self.shown.iter_mut().flatten().filter(|shown| !shown.shapes.is_empty()) {
            shown.layer = Some(layers.len());
            layers.push((Blend::Normal, std::mem::take(&mut shown.shapes), Vec::new()));
        }
    }

    /// Layer `rank` begins, after `ranges` ranges; `true`: it is one of [`Asides::append`].
    pub(super) fn reach(&mut self, rank: usize, ranges: usize) -> bool {
        let shown = self.shown.iter_mut().flatten().find(|shown| shown.layer == Some(rank));
        shown.map(|shown| shown.range = Some(ranges)).is_some()
    }

    /// Ranges of the screen itself, among `ranges`.
    pub(super) fn before(&self, ranges: usize) -> usize {
        self.shown.iter().flatten().filter_map(|shown| shown.range).min().unwrap_or(ranges)
    }

    /// Makes the images that the frame lacks, and records what the packs draw in them.
    pub(super) fn record(
        &mut self,
        (device, format): (&wgpu::Device, wgpu::TextureFormat),
        scale: u32,
        shaders: &mut PackShaders,
    ) {
        for (shown, image) in self.shown.iter().zip(&mut self.images) {
            let Some(shown) = shown else { continue };
            let size = shown.size(device, scale);
            if image.as_ref().is_none_or(|image| image.size != size) {
                *image = Some(Image::new(device, format, size));
            }
        }
        let chart = Aside::PieChart as usize;
        self.slices_of_packs = false;
        if let (Some(shown), Some(image)) = (&self.shown[chart], &self.images[chart]) {
            self.slices_of_packs = record_slices(&shown.slices, image.size, scale as f32, shaders);
        }
    }
}

impl Image {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: (u32, u32)) -> Image {
        let view = |format, usage| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("drawn aside for the interface"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            texture.create_view(&Default::default())
        };
        let depth = view(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::empty());
        Image { size, color: view(format, wgpu::TextureUsages::TEXTURE_BINDING), depth }
    }
}

/// Gives the slices to the packs, in an image of this size; `false`: their programs are not the packs'.
fn record_slices(slices: &[Slice], size: (u32, u32), scale: f32, shaders: &mut PackShaders) -> bool {
    // Improved transparency only changes how the world is drawn.
    let Some(debug) = shaders.families.get(&Family::Debug) else { return false };
    let [Some(fan), Some(quads)] =
        ["debug_primitive_triangle_fan", "debug_primitive_quads"].map(|name| debug.get(name).cloned())
    else {
        return false;
    };
    let draws = &mut shaders.draws;
    let (w, h) = (size.0 as f32, size.1 as f32);
    // Rows from the top, depths from -1000 to 1000.
    let units = Mat4::from_scale(Vec3::new(2.0 / w, -2.0 / h, 0.0005));
    draws.set(Block::Projection(Mat4::from_translation(Vec3::new(-1.0, 1.0, 0.5)) * units));
    draws.set(Block::Transforms(Transforms::default()));
    draws.set(Block::Fog(None));
    draws.aim(Some(size));
    draws.new_batch();
    for slice in slices {
        let vertices = |corners: &[[f32; 2]], argb: u32| -> Vec<vertices::Vertex> {
            let [b, g, r, a] = argb.to_le_bytes();
            // Its centre is 5 units above that of the image.
            let place = |[x, y]: [f32; 2]| [w / 2.0 + x * scale, h / 2.0 + (y - 5.0) * scale, 0.0];
            let one = |corner: &[f32; 2]| vertices::Vertex {
                position: place(*corner),
                color: [r, g, b, a],
                ..Default::default()
            };
            corners.iter().map(one).collect()
        };
        draws.push(SLICES, &fan, &[], None, Vertices::World(&vertices(&slice.fan, slice.colors[0])));
        draws.push(SLICES, &quads, &[], None, Vertices::World(&vertices(&slice.edge, slice.colors[1])));
    }
    true
}

#[cfg(test)]
impl Gui {
    /// Size of the last image of `kind`.
    pub(crate) fn size_of(&self, kind: Aside) -> Option<(u32, u32)> {
        self.packs.as_ref()?.asides.images[kind as usize].as_ref().map(|image| image.size)
    }
}
