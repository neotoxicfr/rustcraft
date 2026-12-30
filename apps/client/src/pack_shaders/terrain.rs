//! Terrain by the shaders of packs. Their programs find each face in a buffer, by the number of the vertex: what is its
//! own in 32 bytes, then its corners in 128, shared by all the faces that have the same. The meshes are written out so as
//! they are sent, and nothing is made for our own drawing. As in the game, a draw is a section of a layer, its place, its
//! fade and where its faces are come with it as a vertex buffer, and the faces of water and glass have an order of their
//! own.

use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use hashbrown::HashMap;
use rc_mesh::blocks::{BUCKETS, BlockMesh, Face, NO_TINT, Tables, face_offset, quad_of, vertex_color};
use rc_mesh::fluid::{DOUBLE_FACE, FluidQuad, back_face};
use wgpu::util::DeviceExt;

use super::atlas::{Atlases, BLOCKS};
use super::draws::{Draws, Held, Layer, Sampling, Texture};
use super::fx::{LEVELS, View};
use super::pipelines::{Family, PackPipeline, PackShaders, Pencils};
use super::uniforms::Block;
use super::vertices::Order;
use crate::arena::Arena;
use crate::oit::Stage;
use crate::render::quad_center;
use crate::render::upload::Uploader;
use crate::render::upload::per_frame::FrameBuffer;

/// What a face has for itself, as the programs read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct FaceRecord {
    /// Of its block, from the lowest corner of the section: 7, and 15 for each block, on the three axes; then nothing.
    place: [u8; 4],
    /// Nothing, red, green, blue.
    tint: [u8; 4],
    /// Of each corner: what the tint is multiplied by.
    brightness: [u8; CORNERS],
    /// Of each corner, of the blocks then of the sky: 16 per level.
    light: [[u8; 2]; CORNERS],
    /// Rank of its [`Shape`] among those of the column.
    shape: u32,
    _unused: [u32; 2],
}

/// Each corner of a face: its place from the one of the block, then in the atlas.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Shape([[f32; 8]; CORNERS]);

const CORNERS: usize = 4;
/// The buffer is shared by pieces of the size of a [`FaceRecord`].
const UNIT_BYTES: u64 = size_of::<FaceRecord>() as u64;
const SHAPE_UNITS: u32 = (size_of::<Shape>() / size_of::<FaceRecord>()) as u32;
/// The programs count by 16 bytes.
const TEXELS: u32 = UNIT_BYTES as u32 / 16;
const INDICES: u32 = 6;
const FACE_INDEX_BYTES: u64 = INDICES as u64 * 4;

/// Place, share of the fade gone by and faces of a section in a layer, as the programs read them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Section {
    /// Block of its lowest corner.
    origin: [i32; 3],
    visibility: f32,
    /// Where its faces start, then the shapes they count from.
    faces: i32,
    shapes: i32,
}

/// Indexed draw of a section, as the card reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Command {
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

/// Writes meshes out: what it takes to know the corners of a face.
pub(crate) struct Expander {
    tables: Arc<Tables>,
    offsets: Vec<f32>,
    /// Of each image of the blocks in the atlas: left, top, right, bottom.
    places: Vec<[f32; 4]>,
    /// Of the atlas.
    stamp: u32,
}

/// Mesh of a column, written out.
pub(crate) struct Expanded {
    /// Of the atlas whose images it reads.
    stamp: u32,
    /// Of the solid, cutout and translucent layers, one after the other.
    faces: Vec<FaceRecord>,
    shapes: Vec<Shape>,
    /// First face of each section in each layer, from the first one of the layer, with one more entry for the end.
    pub starts: [Vec<u32>; 3],
    /// Middle of each translucent face, from the lowest corner of the column. Of a flat pool too: a program may move its
    /// corners (waves), and its faces then hide one another.
    pub centers: Vec<[f32; 3]>,
}

impl Expanded {
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&*self.faces) + size_of_val(&*self.shapes)
    }

    /// Faces of a layer.
    fn count(&self, layer: usize) -> u32 {
        self.starts[layer].last().copied().unwrap_or(0)
    }
}

/// Shapes of a column being written out: each is kept once.
#[derive(Default)]
struct Shapes {
    all: Vec<Shape>,
    /// By the baked face, or by the bytes of the shape for a face that carries its corners.
    baked: HashMap<u32, u32>,
    others: HashMap<[u32; CORNERS * 8], u32>,
}

impl Shapes {
    fn baked(&mut self, quad: u32, shape: impl FnOnce() -> Shape) -> u32 {
        *self.baked.entry(quad).or_insert_with(|| {
            self.all.push(shape());
            self.all.len() as u32 - 1
        })
    }

    fn other(&mut self, shape: Shape) -> u32 {
        *self.others.entry(bytemuck::cast(shape)).or_insert_with(|| {
            self.all.push(shape);
            self.all.len() as u32 - 1
        })
    }
}

impl Expander {
    /// `expanded` reads the images where they are.
    pub fn knows(&self, expanded: &Expanded) -> bool {
        expanded.stamp == self.stamp
    }

    fn new(tables: &Arc<Tables>, atlases: &Atlases) -> Option<Expander> {
        let (atlas, _) = atlases.get(BLOCKS)?;
        let places = tables.models.texture_names.iter().map(|name| atlas.uv(atlas.sprite(name))).collect();
        Some(Expander { tables: tables.clone(), offsets: tables.offset_table(), places, stamp: atlases.stamp })
    }

    /// `shade`: light of the faces by their direction, that the mesh was made for.
    pub fn expand(&self, mesh: &BlockMesh, shade: &[f32; 6]) -> Expanded {
        let sections = mesh.fluid_starts[0].len().saturating_sub(1);
        let count = |layer: usize| {
            let quads = &mesh.fluids[layer];
            mesh.layers[layer].len() + quads.len() + quads.iter().filter(|quad| is_double(quad)).count()
        };
        let mut faces = Vec::with_capacity([0, 1, 2].map(count).iter().sum());
        let mut shapes = Shapes::default();
        let mut centers = Vec::with_capacity(count(2));
        let starts = [0, 1, 2].map(|layer| {
            let first = faces.len();
            let mut starts = Vec::with_capacity(sections + 1);
            for section in 0..sections {
                starts.push((faces.len() - first) as u32);
                // Block faces are kept by the direction they look at.
                for group in mesh.starts[layer].chunks_exact(sections + 1).take(BUCKETS) {
                    for face in &mesh.layers[layer][group[section] as usize..group[section + 1] as usize] {
                        faces.push(self.block_face(face, shade, section, &mut shapes));
                    }
                }
                let quads = &mesh.fluid_starts[layer];
                for quad in &mesh.fluids[layer][quads[section] as usize..quads[section + 1] as usize] {
                    let sides = [Some(*quad), is_double(quad).then(|| back_face(quad))];
                    for side in sides.iter().flatten() {
                        faces.push(self.quad(side, section, &mut shapes));
                        if layer == 2 {
                            centers.push(quad_center(&side.corners));
                        }
                    }
                }
            }
            starts.push((faces.len() - first) as u32);
            starts
        });
        Expanded { stamp: self.stamp, faces, shapes: shapes.all, starts, centers }
    }

    fn block_face(&self, face: &Face, shade: &[f32; 6], section: usize, shapes: &mut Shapes) -> FaceRecord {
        let [place, _, tint, light_a, light_b, grays] = *face;
        let rank = quad_of(face);
        let quad = &self.tables.models.quads[rank as usize];
        let height = ((place >> 8) & 0xfff) as i32 - section as i32 * 16;
        let block = [(place & 15) as f32, height as f32, ((place >> 4) & 15) as f32];
        let offset = face_offset(&self.offsets, face);
        let shade = shade[quad.shade_dir as usize];
        let lights = [light_a, light_a >> 16, light_b, light_b >> 16];
        FaceRecord {
            place: packed_place(std::array::from_fn(|axis| block[axis] + offset[axis])),
            tint: tint_bytes(tint),
            brightness: std::array::from_fn(|i| vertex_color((grays >> (i * 8)) as u8, shade, NO_TINT) as u8),
            light: lights.map(|light| (light as u16).to_le_bytes()),
            shape: shapes.baked(rank, || self.shape(quad.texture, |i| (quad.pos[i], quad.uv[i]))),
            _unused: [0; 2],
        }
    }

    /// A face that carries its corners and their colours: its tint is the colour of the brightest corner.
    fn quad(&self, quad: &FluidQuad, section: usize, shapes: &mut Shapes) -> FaceRecord {
        let bottom = (section * 16) as f32;
        let at = |i: usize, axis: usize| quad.corners[i][axis] - if axis == 1 { bottom } else { 0.0 };
        let block: [f32; 3] = std::array::from_fn(|axis| ((at(0, axis) + at(2, axis)) / 2.0).floor().clamp(0.0, 16.0));
        let brightest = |color: u32| color.to_le_bytes()[..3].iter().copied().max().unwrap_or(0);
        let tint = quad.colors.into_iter().max_by_key(|color| brightest(*color)).unwrap_or(NO_TINT);
        let most = u32::from(brightest(tint)).max(1);
        FaceRecord {
            place: packed_place(block),
            tint: tint_bytes(tint),
            brightness: quad.colors.map(|color| ((u32::from(brightest(color)) * 255 + most / 2) / most) as u8),
            light: quad.light.map(u16::to_le_bytes),
            shape: shapes.other(self.shape(quad.texture & !DOUBLE_FACE, |i| {
                (std::array::from_fn(|axis| at(i, axis) - block[axis]), [quad.corners[i][3], quad.corners[i][4]])
            })),
            _unused: [0; 2],
        }
    }

    fn shape(&self, texture: u32, corner: impl Fn(usize) -> ([f32; 3], [f32; 2])) -> Shape {
        Shape(std::array::from_fn(|i| {
            let ([x, y, z], at) = corner(i);
            let [u, v] = self.uv(texture, at);
            [x, y, z, u, v, 0.0, 0.0, 0.0]
        }))
    }

    /// Place in the atlas of `at`, from 0 to 1 over the image.
    fn uv(&self, texture: u32, at: [f32; 2]) -> [f32; 2] {
        let [left, top, right, bottom] = self.places[texture as usize];
        [left + (right - left) * at[0], top + (bottom - top) * at[1]]
    }
}

fn is_double(quad: &FluidQuad) -> bool {
    quad.texture & DOUBLE_FACE != 0
}

/// To the nearest fifteenth of a block, half a block under the section to a block over it.
fn packed_place(at: [f32; 3]) -> [u8; 4] {
    let [x, y, z] = at.map(|v| ((v * 15.0 + 0.5).floor() as i32 + 7) as u8);
    [x, y, z, 0]
}

fn tint_bytes(argb: u32) -> [u8; 4] {
    let [b, g, r, _] = argb.to_le_bytes();
    [0, r, g, b]
}

/// Pieces that a place can tell apart in a page: the page is in the bits above.
const PAGE_SHIFT: u32 = 22;
const PAGE_BYTES: Range<u64> = 4 << 20..128 << 20;

/// Buffer shared by columns, by pieces.
struct Page {
    buffer: wgpu::Buffer,
    free: Arena,
    held: u32,
}

/// What a kind of pages holds.
#[derive(Clone, Copy, Debug)]
enum Holds {
    /// The shapes of a column, then its faces.
    Faces,
    /// Indices of the translucent faces, numbered from the first one of their column.
    Order,
}

/// Pages of a kind. Each new one holds as much as all those before, for there to be few of them; one that nothing is in
/// any more goes away.
struct Pages {
    holds: Holds,
    pages: Vec<Option<Page>>,
}

impl Pages {
    fn new(holds: Holds) -> Pages {
        Pages { holds, pages: Vec::new() }
    }

    /// Of a piece.
    fn piece_bytes(&self) -> u64 {
        match self.holds {
            Holds::Faces => UNIT_BYTES,
            Holds::Order => FACE_INDEX_BYTES,
        }
    }

    /// Room for `pieces` that follow one another; `None`: more than a buffer holds, or none.
    fn take(&mut self, device: &wgpu::Device, pieces: u32) -> Option<u32> {
        if pieces == 0 {
            return None;
        }
        for (rank, page) in self.pages.iter_mut().enumerate() {
            let Some(page) = page else { continue };
            if let Some(at) = page.free.alloc(pieces) {
                page.held += pieces;
                return Some((rank as u32) << PAGE_SHIFT | at);
            }
        }
        let (bytes, limits) = (self.piece_bytes(), device.limits());
        let readable = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        let most = (readable / bytes).min(1 << PAGE_SHIFT) as u32;
        let so_far: u32 = self.pages.iter().flatten().map(|page| page.free.capacity).sum();
        let [least, enough] = [PAGE_BYTES.start, PAGE_BYTES.end].map(|size| (size / bytes) as u32);
        let room = so_far.clamp(least, enough).max(pieces).min(most);
        if pieces > room {
            eprintln!(
                "terrain for the shaders of packs: a column of {} KB is not drawn",
                (u64::from(pieces) * bytes) >> 10
            );
            return None;
        }
        let (label, usage) = match self.holds {
            Holds::Faces => ("terrain for the shaders of packs", wgpu::BufferUsages::STORAGE),
            Holds::Order => ("translucent faces for the shaders of packs", wgpu::BufferUsages::INDEX),
        };
        let read_by_tests = if cfg!(test) { wgpu::BufferUsages::COPY_SRC } else { wgpu::BufferUsages::empty() };
        let mut free = Arena::new(room);
        let at = free.alloc(pieces)?;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: u64::from(room) * bytes,
            usage: usage | wgpu::BufferUsages::COPY_DST | read_by_tests,
            mapped_at_creation: false,
        });
        let rank = self.pages.iter().position(Option::is_none).unwrap_or(self.pages.len());
        if rank == self.pages.len() {
            self.pages.push(None);
        }
        self.pages[rank] = Some(Page { buffer, free, held: pieces });
        Some((rank as u32) << PAGE_SHIFT | at)
    }

    fn give_back(&mut self, (at, pieces): (u32, u32)) {
        let (rank, at) = split(at);
        let Some(place) = self.pages.get_mut(rank).filter(|_| pieces > 0) else { return };
        let Some(page) = place else { return };
        page.free.release(at, pieces);
        page.held -= pieces;
        if page.held == 0 {
            *place = None;
        }
    }

    fn page(&self, rank: usize) -> Option<&Page> {
        self.pages.get(rank)?.as_ref()
    }

    /// Bytes that the columns take, and those of the buffers.
    fn bytes(&self) -> [u64; 2] {
        let pages = self.pages.iter().flatten();
        pages.fold([0; 2], |[held, all], page| {
            let bytes = |pieces: u32| u64::from(pieces) * self.piece_bytes();
            [held + bytes(page.held), all + bytes(page.free.capacity)]
        })
    }
}

/// Page, then place in it.
fn split(at: u32) -> (usize, u32) {
    ((at >> PAGE_SHIFT) as usize, at & ((1 << PAGE_SHIFT) - 1))
}

/// Where a column is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// First piece and count: the shapes, then the faces layer by layer.
    held: (u32, u32),
    shapes: u32,
    /// Faces of the solid and cutout layers together.
    opaque: u32,
    /// Place and count of the order of the translucent faces.
    pub translucent: (u32, u32),
}

impl Place {
    pub fn faces(self) -> u32 {
        self.opaque + self.translucent.1
    }
}

/// What a frame draws of the terrain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Solid,
    Cutout,
    Translucent,
    /// The translucent layer in improved transparency.
    Stage(Stage),
}

impl Part {
    const COUNT: usize = 6;

    fn index(self) -> usize {
        match self {
            Part::Solid => 0,
            Part::Cutout => 1,
            Part::Translucent => 2,
            Part::Stage(Stage::Bounds) => 3,
            Part::Stage(Stage::Trans) => 4,
            Part::Stage(Stage::Accum) => 5,
        }
    }

    fn layer(self) -> usize {
        self.index().min(2)
    }
}

/// Pages that a draw reads: of the faces, then of their order for the translucent ones.
type Read = (usize, Option<usize>);

/// Draws that follow one another from the same pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Batch {
    read: Read,
    first: u32,
    count: u32,
}

/// Where a column that has just been meshed goes.
pub(crate) enum Sending {
    /// To our own buffers.
    Ours,
    ToPacks(Expanded),
    /// Nowhere, it has to be meshed again: it was for shaders that no longer draw, or for an atlas made again since.
    Again,
}

impl Sending {
    /// `now`: what writes the meshes out at this moment. `expanded`: what was written out with the mesh.
    pub fn of(now: Option<&Expander>, expanded: Option<Expanded>) -> Sending {
        match (now, expanded) {
            (None, None) => Sending::Ours,
            (Some(now), Some(expanded)) if now.knows(&expanded) => Sending::ToPacks(expanded),
            _ => Sending::Again,
        }
    }
}

/// The terrain on the card, and what a frame draws of it.
pub(crate) struct Terrain {
    device: wgpu::Device,
    pub expander: Arc<Expander>,
    /// Exponent of the anisotropic filtering; 0: none. It follows the choice of the player at once, when the atlas waits
    /// for the end of the choices.
    pub anisotropy: u8,
    faces: Pages,
    order: Pages,
    /// Faces that these indices go for, those of the opaque layers.
    in_order: (u32, wgpu::Buffer),
    /// Sections drawn, once for each layer, those of a column together, and the first one of each column.
    sections: Vec<Section>,
    columns: Vec<((i32, i32), u32)>,
    placed: FrameBuffer,
    /// By layer.
    listed: [Vec<(Read, Command)>; 3],
    commands: Vec<Command>,
    sent: FrameBuffer,
    batches: [Vec<Batch>; 3],
    /// A section showed only a share of itself in the last frame.
    fading: bool,
    /// By page of the faces.
    held: Vec<[Option<Held>; Part::COUNT]>,
}

fn quad_indices(device: &wgpu::Device, faces: u32) -> (u32, wgpu::Buffer) {
    let contents = Order::Quads.indices(faces * CORNERS as u32);
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("faces in order for the shaders of packs"),
        contents: bytemuck::cast_slice(&contents),
        usage: wgpu::BufferUsages::INDEX,
    });
    (faces, buffer)
}

impl Terrain {
    fn new(device: &wgpu::Device, expander: Expander) -> Terrain {
        Terrain {
            device: device.clone(),
            expander: Arc::new(expander),
            anisotropy: 0,
            faces: Pages::new(Holds::Faces),
            order: Pages::new(Holds::Order),
            in_order: quad_indices(device, 1 << 12),
            sections: Vec::new(),
            columns: Vec::new(),
            placed: FrameBuffer::new("sections for the shaders of packs", wgpu::BufferUsages::VERTEX, 1 << 12),
            listed: Default::default(),
            commands: Vec::new(),
            sent: FrameBuffer::new("terrain draws for the shaders of packs", wgpu::BufferUsages::INDIRECT, 1 << 12),
            batches: Default::default(),
            fading: false,
            held: Default::default(),
        }
    }

    /// `true`: the images are elsewhere in the atlas, the terrain has to be written out again.
    pub fn follow(&mut self, atlases: &Atlases) -> bool {
        let moved = self.expander.stamp != atlases.stamp;
        if let Some(expander) = Expander::new(&self.expander.tables, atlases).filter(|_| moved) {
            self.expander = Arc::new(expander);
        }
        moved
    }

    /// Sends a column. `order`: its translucent faces in the order to draw them.
    pub fn send(
        &mut self,
        (queue, up): (&wgpu::Queue, &mut Uploader),
        column: &Expanded,
        order: impl FnOnce() -> Vec<u32>,
    ) -> Place {
        let mut place = Place::default();
        let shapes = column.shapes.len() as u32 * SHAPE_UNITS;
        let pieces = shapes + column.faces.len() as u32;
        let Some(at) = self.faces.take(&self.device, pieces) else { return place };
        let (rank, first) = split(at);
        if let Some(page) = self.faces.page(rank) {
            let at = |piece: u32| u64::from(piece) * UNIT_BYTES;
            up.write(queue, &page.buffer, at(first), bytemuck::cast_slice(&column.shapes));
            up.write(queue, &page.buffer, at(first + shapes), bytemuck::cast_slice(&column.faces));
        }
        (place.held, place.shapes) = ((at, pieces), shapes);
        place.opaque = column.count(0) + column.count(1);
        let translucent = column.count(2);
        place.translucent = self.order.take(&self.device, translucent).map_or((0, 0), |at| (at, translucent));
        if place.translucent.1 > 0 {
            self.send_order((queue, up), place.translucent.0, &order());
        }
        place
    }

    /// Sends the order of translucent faces, given by their ranks in their column, for the places from `at` on.
    pub fn send_order(&self, (queue, up): (&wgpu::Queue, &mut Uploader), at: u32, order: &[u32]) {
        let (rank, first) = split(at);
        let Some(Page { buffer, .. }) = self.order.page(rank) else { return };
        let corners = order.iter().flat_map(|face| [0, 1, 2, 2, 3, 0].map(|corner| face * 4 + corner));
        let indices: Vec<u32> = corners.collect();
        up.write(queue, buffer, u64::from(first) * FACE_INDEX_BYTES, bytemuck::cast_slice(&indices));
    }

    pub fn give_back(&mut self, place: Place) {
        self.faces.give_back(place.held);
        self.order.give_back(place.translucent);
    }

    pub fn clear(&mut self) {
        [&mut self.faces, &mut self.order].into_iter().for_each(|pages| pages.pages.clear());
        self.begin_lists();
        self.batches = Default::default();
    }

    /// Bytes on the card that the faces take, and those of the buffers.
    pub fn bytes(&self) -> [u64; 2] {
        let [[a, b], [c, d]] = [&self.faces, &self.order].map(Pages::bytes);
        [a + c, b + d]
    }

    /// Starts the lists of what is in the field: see [`Terrain::list`].
    pub fn begin_lists(&mut self) {
        self.sections.clear();
        self.columns.clear();
        self.listed.iter_mut().for_each(Vec::clear);
    }

    /// Adds a section, from the nearest to the farthest; those of a column follow one another. `starts`: see
    /// [`Expanded::starts`]. Gives its faces.
    pub fn list(&mut self, column: (i32, i32), place: Place, starts: [&[u32]; 3], section: usize, min_y: i32) -> u32 {
        let faces = |layer: usize| starts[layer].get(section..section + 2).map_or(0..0, |s: &[u32]| s[0]..s[1]);
        let solid = starts[0].last().copied().unwrap_or(0);
        let (page, first) = split(place.held.0);
        let origin = [column.0 * 16, min_y + section as i32 * 16, column.1 * 16];
        let mut drawn = 0;
        for layer in 0..3 {
            let of_layer = faces(layer);
            let missing = place.held.1 == 0 || layer == 2 && place.translucent.1 == 0;
            if of_layer.is_empty() || missing {
                continue;
            }
            let count = of_layer.end - of_layer.start;
            // The translucent faces are numbered from the first one of their column.
            let (before, first_index, order) = if layer == 2 {
                let (order, at) = split(place.translucent.0);
                (place.opaque, (at + of_layer.start) * INDICES, Some(order))
            } else {
                if count > self.in_order.0 {
                    self.in_order = quad_indices(&self.device, count.next_power_of_two());
                }
                (if layer == 1 { solid } else { 0 } + of_layer.start, 0, None)
            };
            let rank = self.sections.len() as u32;
            if self.columns.last().is_none_or(|(last, _)| *last != column) {
                self.columns.push((column, rank));
            }
            let texel = |piece: u32| ((first + piece) * TEXELS) as i32;
            let (faces, shapes) = (texel(place.shapes + before), texel(0));
            self.sections.push(Section { origin, visibility: 0.0, faces, shapes });
            let command =
                Command { indices: count * INDICES, instances: 1, first_index, base_vertex: 0, first_instance: rank };
            self.listed[layer].push(((page, order), command));
            drawn += count;
        }
        drawn
    }

    /// Sends the draws of the sections listed. What hides goes page by page, what blends from the farthest to the nearest.
    pub fn end_lists(&mut self, (queue, up): (&wgpu::Queue, &mut Uploader)) {
        self.commands.clear();
        for (layer, (listed, batches)) in self.listed.iter_mut().zip(&mut self.batches).enumerate() {
            if layer == 2 {
                listed.reverse();
            } else {
                listed.sort_by_key(|(read, _)| *read);
            }
            batches.clear();
            for draws in listed.chunk_by(|a, b| a.0 == b.0) {
                let (first, count) = (self.commands.len() as u32, draws.len() as u32);
                batches.push(Batch { read: draws[0].0, first, count });
                self.commands.extend(draws.iter().map(|(_, command)| *command));
            }
        }
        self.sent.write(up, queue, bytemuck::cast_slice(&self.commands));
    }

    /// Sends the places of the sections listed, with the share of its fade that each column has gone through; nothing if
    /// neither the lists (`listed`) nor the fades have moved since the last frame.
    pub fn send_sections(
        &mut self,
        (queue, up): (&wgpu::Queue, &mut Uploader),
        listed: bool,
        fading: bool,
        visibility: impl Fn((i32, i32)) -> f32,
    ) {
        // Once more when the last fade ends.
        let faded = std::mem::replace(&mut self.fading, fading);
        if !(listed || fading || faded) {
            return;
        }
        let ends = self.columns.iter().skip(1).map(|(_, first)| *first as usize).chain([self.sections.len()]);
        for ((column, first), end) in self.columns.iter().zip(ends) {
            let visibility = visibility(*column);
            self.sections[*first as usize..end].iter_mut().for_each(|section| section.visibility = visibility);
        }
        self.placed.write(up, queue, bytemuck::cast_slice(&self.sections));
    }

    /// Draws a part. Changes the pipeline, the group 0, the first vertex buffer and the index buffer. `indirect`: the card
    /// may read the commands with their first instance.
    pub fn draw(&self, draws: &Draws, part: Part, indirect: bool, pass: &mut wgpu::RenderPass<'_>) {
        let batches = &self.batches[part.layer()];
        let (Some(placed), Some(sent)) = (self.placed.buffer(), self.sent.buffer()) else { return };
        for batch in batches {
            let (page, order) = batch.read;
            let Some(held) = self.held.get(page).and_then(|parts| parts[part.index()].as_ref()) else { continue };
            let order = order.map(|order| self.order.page(order));
            let indices = match &order {
                Some(None) => continue,
                Some(Some(page)) => &page.buffer,
                None => &self.in_order.1,
            };
            draws.bind(held, pass);
            pass.set_vertex_buffer(0, placed.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            let commands = batch.first as usize..(batch.first + batch.count) as usize;
            if indirect {
                let at = (commands.start * size_of::<Command>()) as u64;
                pass.multi_draw_indexed_indirect(sent, at, batch.count);
                continue;
            }
            for c in &self.commands[commands] {
                let indices = c.first_index..c.first_index + c.indices;
                pass.draw_indexed(indices, c.base_vertex, c.first_instance..c.first_instance + 1);
            }
        }
    }

    /// Draws of the lists, by layer.
    #[cfg(test)]
    pub fn draw_counts(&self) -> [usize; 3] {
        self.listed.each_ref().map(Vec::len)
    }
}

impl PackShaders {
    /// Room for the terrain, if they draw it. After the atlases, and for a world that nothing of has been sent yet.
    pub fn load_terrain(&mut self, device: &wgpu::Device, tables: &Arc<Tables>) {
        let atlases = self.atlases.as_ref().filter(|_| self.families.contains_key(&Family::Terrain));
        let expander = atlases.and_then(|atlases| Expander::new(tables, atlases));
        let anisotropy = atlases.map_or(0, Atlases::anisotropy);
        self.terrain = expander.map(|expander| Terrain { anisotropy, ..Terrain::new(device, expander) });
    }

    /// What the programs of the terrain read in this frame, under the projection in use. `levels`: image of the light
    /// levels, the same one from one frame to the next. After the entities.
    pub fn record_terrain(&mut self, view: &View<'_>, levels: &wgpu::Texture) {
        let Some(terrain) = &self.terrain else { return };
        let anisotropy = terrain.anisotropy;
        let pages: Vec<_> = terrain.faces.pages.iter().map(|page| Some(page.as_ref()?.buffer.clone())).collect();
        let (levels, boats) = (self.levels(levels), self.targets.boats());
        let Some(pencils) = self.pencils(Family::Terrain) else { return };
        let Some((atlas, image)) = pencils.atlases.and_then(|atlases| atlases.get(BLOCKS)) else { return };
        let atlas = [atlas.width as i32, atlas.height as i32];
        let Pencils { pipelines, draws, .. } = pencils;
        draws.set(Block::Fog(Some(view.fog)));
        draws.set(Block::Terrain { model_view: view.rotation, atlas });
        let smooth =
            Sampling { smooth_when_small: true, smooth_when_large: true, mipmaps: true, repeat: false, anisotropy };
        let mut textures = vec![
            Texture { name: "Sampler0", view: image, sampling: smooth },
            Texture { name: "Sampler2", view: &levels, sampling: LEVELS },
        ];
        // The water keeps out of the boats.
        let boats = boats.filter(|_| draws.len(Family::Entities, Layer::Last) > 0);
        textures.extend(boats.iter().map(|view| Texture {
            name: "WaterMaskSampler",
            view,
            sampling: Sampling::default(),
        }));
        let end = if boats.is_some() { "_check_water_mask" } else { "" };
        let translucent = pipelines.get(&format!("terrain_translucent_multi_draw{end}"));
        let stages = translucent.and_then(|pipeline| pipeline.stages.get()).filter(|_| draws.in_stages());
        let held = pages.iter().map(|page| {
            let mut held: [Option<Held>; Part::COUNT] = Default::default();
            let Some(page) = page else { return held };
            let mut hold = |part: Part, pipeline: Option<&Arc<PackPipeline>>| {
                held[part.index()] = pipeline.and_then(|pipeline| draws.hold(pipeline, &textures, Some(page)));
            };
            hold(Part::Solid, pipelines.get("terrain_solid_multi_draw"));
            hold(Part::Cutout, pipelines.get("terrain_cutout_multi_draw"));
            match stages {
                Some(stages) => {
                    for (stage, pipeline) in Stage::ALL.into_iter().zip(stages) {
                        hold(Part::Stage(stage), Some(pipeline));
                    }
                }
                None => hold(Part::Translucent, translucent),
            }
            held
        });
        let held = held.collect();
        if let Some(terrain) = &mut self.terrain {
            terrain.held = held;
        }
    }
}

#[cfg(test)]
#[path = "tests_ecarts_sh17.rs"]
mod tests_ecarts_sh17;
