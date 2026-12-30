//! What a frame draws with the pipelines of the packs: recorded while the frame is prepared, sent in one go, then put in
//! the passes at the place of our own draws. The vertices have the bytes and the numbers they have in the game.

use std::collections::BTreeMap;
use std::sync::Arc;

use hashbrown::HashMap;
use wgpu::util::DeviceExt;

use super::oit::StageImages;
use super::pipelines::{Family, Given, PackPipeline};
use super::uniforms::{Block, FrameValues};
use super::vertices::{Order, Vertex};
use crate::oit::Stage;
use crate::render::upload::Uploader;
use crate::render::upload::per_frame::FrameBuffer;

/// When the frame draws a part of a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Layer {
    /// Before the translucent terrain.
    Solid,
    /// Right after [`Layer::Solid`], but in the stages of improved transparency: what blends there.
    Blended,
    /// Over the opaque models, before what blends: the cracks of these models.
    OnModels,
    /// After the translucent terrain; just before it for the cracks of what blends.
    Translucent,
    /// What hides the water, in an image of its own before the world (`targets.rs`); then, among the traces, the texts
    /// of the debug displays.
    Last,
    /// Clouds of improved transparency, in an image of their own before its stages (`targets.rs`).
    Apart,
    /// Over the world, whatever hides it.
    Front,
    /// Over [`Layer::Front`]: what the debug displays show on top.
    OnTop,
    /// Among the traces of the debug displays, each at its place there: fishing lines and what is opaque, then what
    /// is not.
    Traces,
    BlendedTraces,
    /// After the hand.
    Crosshair,
    /// Hand of the player.
    Hand(Phase),
    /// Item that stands before the eyes: the totem.
    Eyes(Phase),
    /// Models in the screens.
    Screen(Phase),
    /// Icons of the items, on the image that holds them all: see [`Draws::aim`].
    Icons(Phase),
    /// Shapes that the outlines of the glowing entities go around, on an image of their own.
    Silhouettes,
    /// Improved transparency, by its three pipelines: what would be in [`Layer::Blended`], [`Layer::Translucent`] or
    /// [`Layer::BlendedTraces`] without the option. Recorded there, it comes here by itself.
    Stage(Stage),
}

impl Layer {
    /// Gathered by improved transparency.
    fn is_gathered(self) -> bool {
        matches!(self, Layer::Blended | Layer::Translucent | Layer::BlendedTraces)
    }
}

/// Part of a place that has its own depth. Our own solid draws go between the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Phase {
    Solid,
    Translucent,
}

/// Vertices of a draw. A program may count on their numbers to tell the corners apart: they are those of the game.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Vertices<'a> {
    /// In a buffer of their own: from 0.
    Own(&'a [Vertex]),
    /// In a buffer of their own, of which the game draws only a part: from this number.
    From(u32, &'a [Vertex]),
    /// In the buffer that everything on the screen shares: after those of the draws before.
    Interface(&'a [Vertex]),
    /// In the buffer that the things of a batch share: see [`Draws::new_batch`].
    World(&'a [Vertex]),
    /// The same, whose faces are drawn in this order: the numbers of the vertices stay what they are.
    Sorted(&'a [Vertex], &'a [u32]),
    /// This many, without data: the program makes them from their numbers.
    Numbered(u32),
}

/// How a program reads an image. By default: its exact texels, up to its edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Sampling {
    pub repeat: bool,
    /// Seen smaller than it is: blend of the texels.
    pub smooth_when_small: bool,
    pub smooth_when_large: bool,
    pub mipmaps: bool,
    /// Exponent of the anisotropic filtering, for an image that is smooth in every way; 0: none.
    pub anisotropy: u8,
}

/// Image that the programs read under `name`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Texture<'a> {
    pub name: &'a str,
    pub view: &'a wgpu::TextureView,
    pub sampling: Sampling,
}

/// Rank of the stream of [`Vertices::World`].
const WORLD: usize = 2;

pub(crate) struct Draws {
    device: wgpu::Device,
    /// Bytes given to each block that a pipeline reads: the most any of them declares, up to where another can start.
    rooms: BTreeMap<String, usize>,
    /// Size of the image of the frame, then of the one that the draws are for.
    size: (u32, u32),
    target: (u32, u32),
    uniforms: Stream,
    /// Place of the values in use of each block.
    current: BTreeMap<&'static str, u32>,
    /// By kind of [`Vertices`].
    vertices: [Stream; 3],
    /// Where the batch starts among the vertices of the world.
    batch: usize,
    /// By rank in [`Order::INDEXED`]: vertices to serve, then those served and their buffer.
    indices: [(u32, Option<(u32, wgpu::Buffer)>); 3],
    /// Indices of [`Vertices::Sorted`].
    sorted: Stream,
    samplers: HashMap<Sampling, wgpu::Sampler>,
    /// With improved transparency only.
    stages: Option<StageImages>,
    lists: BTreeMap<(Family, Layer), Vec<Draw>>,
    /// Bindings that the draws of the frame ask for, and the rank of each.
    asked: Vec<(Bound, Arc<PackPipeline>)>,
    ranks: HashMap<Bound, usize>,
    groups: Vec<wgpu::BindGroup>,
    /// Those of the last frame, made for the same buffer of uniforms.
    kept: HashMap<Bound, wgpu::BindGroup>,
}

/// Bytes gathered for a frame, and their buffer.
struct Stream {
    bytes: Vec<u8>,
    buffer: FrameBuffer,
}

impl Stream {
    fn new(label: &'static str, usage: wgpu::BufferUsages) -> Stream {
        Stream { bytes: Vec::new(), buffer: FrameBuffer::new(label, usage, 1 << 12) }
    }
}

/// What tells two bindings apart: the layout, then the images and samplers in their order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Bound(wgpu::BindGroupLayout, Vec<Resource>);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Resource {
    Image(wgpu::TextureView),
    Sampler(wgpu::Sampler),
    Buffer(wgpu::Buffer),
}

/// A pipeline of the frame and what it reads.
pub(crate) struct Held {
    pipeline: Arc<PackPipeline>,
    group: usize,
    /// Of its blocks, by binding.
    offsets: Vec<u32>,
}

struct Draw {
    held: Held,
    /// Size of its image.
    target: (u32, u32),
    scissor: Option<[u32; 4]>,
    /// Rank of the stream and place of the vertex 0 in it.
    vertices: Option<(usize, u64)>,
    first: u32,
    count: u32,
    /// Place of its own indices.
    sorted: Option<u32>,
}

impl Draws {
    /// `blocks`: name and size of every block that the pipelines read.
    pub(super) fn new<'a>(device: &wgpu::Device, blocks: impl Iterator<Item = (&'a str, u32)>) -> Draws {
        let apart = device.limits().min_uniform_buffer_offset_alignment as usize;
        let mut rooms: BTreeMap<String, usize> = BTreeMap::new();
        for (name, size) in blocks {
            let room = rooms.entry(name.to_owned()).or_default();
            *room = (*room).max((size as usize).next_multiple_of(apart));
        }
        let vertices = |label| Stream::new(label, wgpu::BufferUsages::VERTEX);
        Draws {
            device: device.clone(),
            rooms,
            size: (0, 0),
            target: (0, 0),
            uniforms: Stream::new("shaders of packs: uniforms", wgpu::BufferUsages::UNIFORM),
            current: BTreeMap::new(),
            vertices: [
                vertices("shaders of packs: vertices"),
                vertices("shaders of packs: vertices of the interface"),
                vertices("shaders of packs: vertices of the world"),
            ],
            batch: 0,
            indices: Default::default(),
            sorted: Stream::new("shaders of packs: sorted faces", wgpu::BufferUsages::INDEX),
            samplers: HashMap::new(),
            stages: None,
            lists: BTreeMap::new(),
            asked: Vec::new(),
            ranks: HashMap::new(),
            groups: Vec::new(),
            kept: HashMap::new(),
        }
    }

    pub(super) fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Forgets the frame before. `stages`: with improved transparency.
    pub fn begin(&mut self, values: &FrameValues, stages: Option<StageImages>) {
        self.size = values.size;
        self.stages = stages;
        self.lists.values_mut().for_each(Vec::clear);
        let streams = self.vertices.iter_mut().chain([&mut self.uniforms, &mut self.sorted]);
        streams.for_each(|stream| stream.bytes.clear());
        self.batch = 0;
        self.current.clear();
        self.set(Block::Globals(values));
        self.aim(None);
    }

    /// The draws that follow are for an image of this size; `None`: for the one of the frame. The programs still get the
    /// size of the frame, like in the game.
    pub fn aim(&mut self, size: Option<(u32, u32)>) {
        self.target = size.unwrap_or(self.size);
        self.set(Block::TargetHeight(self.target.1));
    }

    /// The [`Vertices::World`] that follow are numbered from 0 again. The game empties their buffer several times in a
    /// frame: the world, the hand, what covers the eyes, each icon of an item, each model in a screen are a batch each.
    /// To be recorded one after the other: nothing can be added to a batch once another is started.
    pub fn new_batch(&mut self) {
        self.batch = self.vertices[WORLD].bytes.len();
    }

    /// Values of a block for the draws that follow. Beyond what the game gives, a program reads zeros.
    pub fn set(&mut self, block: Block<'_>) {
        // No program reads it.
        let Some(&room) = self.rooms.get(block.name()) else { return };
        let mut values = block.bytes();
        values.resize(room, 0);
        let bytes = &mut self.uniforms.bytes;
        let same = |at: &u32| bytes[*at as usize..].starts_with(&values);
        if !self.current.get(block.name()).is_some_and(same) {
            self.current.insert(block.name(), bytes.len() as u32);
            bytes.extend(values);
        }
    }

    /// Adds a draw at the end of a list, with the blocks in use. `scissor`: left, top, width and height in pixels of what
    /// it may touch. Every block and every image that the pipeline reads must be given, like in the game, which stops
    /// otherwise; here the draw is left out. With improved transparency, what blends is recorded for its three stages.
    pub fn push(
        &mut self,
        (family, layer): (Family, Layer),
        pipeline: &Arc<PackPipeline>,
        textures: &[Texture<'_>],
        scissor: Option<[u32; 4]>,
        vertices: Vertices<'_>,
    ) {
        let target = self.target;
        let scissor = scissor.map(|[x, y, w, h]| {
            let (left, top) = (x.min(target.0), y.min(target.1));
            [left, top, w.min(target.0 - left), h.min(target.1 - top)]
        });
        let count = match vertices {
            Vertices::Own(v) | Vertices::From(_, v) | Vertices::Interface(v) | Vertices::World(v) => v.len() as u32,
            Vertices::Sorted(v, _) => v.len() as u32,
            Vertices::Numbered(count) => count,
        };
        if pipeline.order.count(count) == 0 || matches!(scissor, Some([_, _, 0, _] | [_, _, _, 0])) {
            return;
        }
        let gathered = self.stages.is_some() && layer.is_gathered();
        let instead = pipeline.stages.get().filter(|_| gathered);
        // Where the buffer of the game starts in the stream, and the first number if it does not follow from the place.
        let (stream, origin, number, data) = match vertices {
            Vertices::Own(data) => (0, 0, Some(0), data),
            Vertices::From(first, data) => (0, 0, Some(first), data),
            Vertices::Interface(data) => (1, 0, None, data),
            Vertices::World(data) | Vertices::Sorted(data, _) => (WORLD, self.batch, None, data),
            Vertices::Numbered(_) => (0, 0, None, [].as_slice()),
        };
        let layout = &pipeline.vertices;
        debug_assert_eq!(layout.stride == 0, data.is_empty(), "{family:?}: vertices for {layout:?}");
        let (mut first, mut place) = (0, None);
        if !data.is_empty() {
            let bytes = &mut self.vertices[stream].bytes;
            let size = layout.stride.max(4) as usize;
            // In a shared buffer, a draw starts at the next multiple of the size of its own vertices.
            let next = (bytes.len() - origin).next_multiple_of(size);
            first = number.unwrap_or((next / size) as u32);
            // The number 0 has a place too, even if nothing is drawn from there.
            let before = first as usize * size;
            let start = origin + next.max(before);
            bytes.resize(start, 0);
            data.iter().for_each(|vertex| layout.write(bytes, vertex));
            place = Some((stream, (start - before) as u64));
        }
        let mut sorted = None;
        if let Vertices::Sorted(_, faces) = vertices {
            debug_assert_eq!((pipeline.order, faces.len() as u32 * 4), (Order::Quads, count), "{family:?}");
            sorted = Some((self.sorted.bytes.len() / size_of::<u32>()) as u32);
            let corners = faces.iter().flat_map(|face| [0, 1, 2, 2, 3, 0].map(|corner| face * 4 + corner));
            self.sorted.bytes.extend(corners.flat_map(u32::to_le_bytes));
        } else if let Some(rank) = Order::INDEXED.iter().position(|order| *order == pipeline.order) {
            self.indices[rank].0 = self.indices[rank].0.max(count);
        }
        let in_stages = Stage::ALL.map(Layer::Stage).into_iter().zip(instead.into_iter().flatten());
        for (layer, pipeline) in in_stages.chain(instead.is_none().then_some((layer, pipeline))) {
            debug_assert_eq!(pipeline.vertices, *layout, "{family:?}: vertices of {layer:?}");
            let Some(held) = self.hold(pipeline, textures, None) else { continue };
            let draw = Draw { held, target, scissor, vertices: place, first, count, sorted };
            self.lists.entry((family, layer)).or_default().push(draw);
        }
    }

    /// What blends in the world is drawn in the stages of improved transparency.
    pub fn in_stages(&self) -> bool {
        self.stages.is_some()
    }

    /// `pipeline` with the blocks in use and these images, for draws whose vertices are not kept here: see
    /// [`Draws::bind`]. `buffer`: the one it reads the faces in, if it does. Before [`Draws::upload`], and for this frame
    /// only.
    pub fn hold(
        &mut self,
        pipeline: &Arc<PackPipeline>,
        textures: &[Texture<'_>],
        buffer: Option<&wgpu::Buffer>,
    ) -> Option<Held> {
        let Some((offsets, resources)) = self.read_by(pipeline, textures, buffer) else {
            debug_assert!(false, "something is not given to a pipeline that reads {:?}", pipeline.given);
            return None;
        };
        let bound = Bound(pipeline.layout.clone(), resources);
        let group = *self.ranks.entry(bound).or_insert_with_key(|bound| {
            self.asked.push((bound.clone(), pipeline.clone()));
            self.asked.len() - 1
        });
        Some(Held { pipeline: pipeline.clone(), group, offsets })
    }

    /// Sets the pipeline and the group 0 of `pass`.
    pub fn bind(&self, held: &Held, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&held.pipeline.pipeline);
        pass.set_bind_group(0, &self.groups[held.group], &held.offsets);
    }

    /// Places of the blocks, then images, samplers and buffer, in the order of the bindings of `pipeline`.
    fn read_by(
        &mut self,
        pipeline: &PackPipeline,
        textures: &[Texture<'_>],
        buffer: Option<&wgpu::Buffer>,
    ) -> Option<(Vec<u32>, Vec<Resource>)> {
        let (mut offsets, mut resources) = (Vec::new(), Vec::new());
        for (_, given) in &pipeline.given {
            // Those of the stages are read texel by texel.
            let texture = |name: &str| {
                let given = textures.iter().find(|texture| texture.name == name);
                let given = given.map(|texture| (texture.view, texture.sampling));
                given.or_else(|| Some((self.stages.as_ref()?.named(name)?, Sampling::default())))
            };
            match given {
                Given::Block { name, .. } => offsets.push(*self.current.get(name.as_str())?),
                Given::Buffer => resources.push(Resource::Buffer(buffer?.clone())),
                Given::Image(name) => resources.push(Resource::Image(texture(name)?.0.clone())),
                Given::Sampler(name) => {
                    let sampling = texture(name)?.1;
                    let device = &self.device;
                    let sampler = self.samplers.entry(sampling).or_insert_with(|| sampler(device, sampling));
                    resources.push(Resource::Sampler(sampler.clone()));
                }
            }
        }
        Some((offsets, resources))
    }

    /// Sends what was recorded: after the last [`Draws::push`], before the first [`Draws::replay`].
    pub fn upload(&mut self, queue: &wgpu::Queue, up: &mut Uploader) {
        for Stream { bytes, buffer } in self.vertices.iter_mut().chain([&mut self.sorted]) {
            buffer.write(up, queue, bytes);
        }
        for ((wanted, made), order) in self.indices.iter_mut().zip(Order::INDEXED) {
            if *wanted > made.as_ref().map_or(0, |(vertices, _)| *vertices) {
                let vertices = wanted.next_power_of_two();
                let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("shaders of packs: indices"),
                    contents: bytemuck::cast_slice(&order.indices(vertices)),
                    usage: wgpu::BufferUsages::INDEX,
                });
                *made = Some((vertices, buffer));
            }
        }
        let another = self.uniforms.buffer.write(up, queue, &self.uniforms.bytes);
        let mut before = std::mem::take(&mut self.kept);
        if another {
            before.clear();
        }
        self.ranks.clear();
        self.groups.clear();
        for (bound, pipeline) in std::mem::take(&mut self.asked) {
            let group = before.remove(&bound).unwrap_or_else(|| self.group(&bound, &pipeline));
            self.groups.push(group.clone());
            self.kept.insert(bound, group);
        }
    }

    fn group(&self, Bound(layout, resources): &Bound, pipeline: &PackPipeline) -> wgpu::BindGroup {
        let mut resources = resources.iter();
        let entries = pipeline.given.iter().filter_map(|(binding, given)| {
            let resource = match given {
                Given::Block { size, .. } => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: self.uniforms.buffer.buffer()?,
                    offset: 0,
                    size: wgpu::BufferSize::new((*size).into()),
                }),
                Given::Image(_) | Given::Sampler(_) | Given::Buffer => match resources.next()? {
                    Resource::Buffer(buffer) => buffer.as_entire_binding(),
                    Resource::Image(view) => wgpu::BindingResource::TextureView(view),
                    Resource::Sampler(sampler) => wgpu::BindingResource::Sampler(sampler),
                },
            };
            Some(wgpu::BindGroupEntry { binding: *binding, resource })
        });
        let entries: Vec<_> = entries.collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shaders of packs"),
            layout,
            entries: &entries,
        })
    }

    /// Draws of a list so far.
    pub fn len(&self, family: Family, layer: Layer) -> usize {
        self.lists.get(&(family, layer)).map_or(0, Vec::len)
    }

    /// Draws a list in `pass`, in the order it was recorded. Changes the pipeline, the group 0, the first vertex
    /// buffer and the index buffer: whoever draws next sets its own.
    pub fn replay(&self, family: Family, layer: Layer, pass: &mut wgpu::RenderPass<'_>) {
        self.replay_some(family, layer, 0..self.len(family, layer), pass);
    }

    /// [`Draws::replay`] for the draws of these ranks.
    pub fn replay_some(
        &self,
        family: Family,
        layer: Layer,
        ranks: std::ops::Range<usize>,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        let draws = self.lists.get(&(family, layer)).and_then(|list| list.get(ranks)).unwrap_or_default();
        // A list is for one image.
        let Some(whole) = draws.first().map(|draw| [0, 0, draw.target.0, draw.target.1]) else { return };
        let mut cut = whole;
        for draw in draws {
            let scissor = draw.scissor.unwrap_or(whole);
            if scissor != cut {
                let [x, y, w, h] = scissor;
                pass.set_scissor_rect(x, y, w, h);
                cut = scissor;
            }
            self.bind(&draw.held, pass);
            if let Some((stream, start)) = draw.vertices
                && let Some(buffer) = self.vertices[stream].buffer.buffer()
            {
                pass.set_vertex_buffer(0, buffer.slice(start..));
            }
            let (order, count) = (draw.held.pipeline.order, draw.count);
            if let (Some(start), Some(buffer)) = (draw.sorted, self.sorted.buffer.buffer()) {
                pass.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(start..start + order.count(count), draw.first as i32, 0..1);
                continue;
            }
            let indices = Order::INDEXED.iter().position(|indexed| *indexed == order);
            match indices.and_then(|rank| self.indices[rank].1.as_ref()) {
                Some((_, buffer)) => {
                    pass.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..order.count(count), draw.first as i32, 0..1);
                }
                None => pass.draw(draw.first..draw.first + count, 0..1),
            }
        }
        if cut != whole {
            let [x, y, w, h] = whole;
            pass.set_scissor_rect(x, y, w, h);
        }
    }

    #[cfg(test)]
    pub(super) fn pipelines_of(&self, family: Family, layer: Layer) -> Vec<&Arc<PackPipeline>> {
        self.lists.get(&(family, layer)).into_iter().flatten().map(|draw| &draw.held.pipeline).collect()
    }

    /// Bindings now held on the card.
    #[cfg(test)]
    pub(super) fn bindings(&self) -> usize {
        self.kept.len()
    }
}

fn sampler(device: &wgpu::Device, sampling: Sampling) -> wgpu::Sampler {
    let filter = |smooth| if smooth { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
    let edge = if sampling.repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("shaders of packs"),
        address_mode_u: edge,
        address_mode_v: edge,
        min_filter: filter(sampling.smooth_when_small),
        mag_filter: filter(sampling.smooth_when_large),
        mipmap_filter: if sampling.mipmaps { wgpu::MipmapFilterMode::Linear } else { wgpu::MipmapFilterMode::Nearest },
        // Without smaller images, the game stops a quarter of a level further, not at 0: it is what tells an image seen
        // smaller from one seen larger.
        lod_max_clamp: if sampling.mipmaps { 1000.0 } else { 0.25 },
        anisotropy_clamp: 1 << sampling.anisotropy,
        ..Default::default()
    })
}
