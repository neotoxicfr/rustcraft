//! Terrain by the shaders of packs. Their programs read a vertex per corner, where ours find a whole face in 24 bytes:
//! the meshes are written out as they are sent, and nothing is made for our own drawing. As in the game, a draw is a
//! section of a layer, its place and its fade come with it as a second vertex buffer, and the faces of water and glass
//! have an order of their own.

use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use rc_mesh::blocks::{BUCKETS, BlockMesh, Face, Tables, offset_face_quad, quad_of, vertex_color};
use rc_mesh::fluid::{DOUBLE_FACE, FluidQuad, back_face};
use wgpu::util::DeviceExt;

use super::atlas::{Atlases, BLOCKS};
use super::draws::{Draws, Held, Sampling, Texture};
use super::fx::{LEVELS, View};
use super::pipelines::{Family, PackPipeline, PackShaders, Pencils};
use super::uniforms::Block;
use super::vertices::Order;
use crate::arena::Arena;
use crate::oit::Stage;
use crate::render::upload::Uploader;
use crate::render::upload::per_frame::FrameBuffer;
use crate::render::{order_free, quad_center};

/// A corner of a face, as the programs read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Corner {
    /// From the lowest corner of the section.
    pub position: [f32; 3],
    /// Red, green, blue, opacity.
    pub color: [u8; 4],
    /// In the atlas.
    pub uv: [f32; 2],
    /// Of the blocks, then of the sky: 16 per level.
    pub light: [i16; 2],
}

const CORNERS: usize = 4;
const FACE_BYTES: u64 = (CORNERS * size_of::<Corner>()) as u64;
const INDICES: u32 = 6;
const FACE_INDEX_BYTES: u64 = INDICES as u64 * 4;

/// Place and share of the fade gone by of a section, as the programs read them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Section {
    /// Block of its lowest corner.
    origin: [i32; 3],
    visibility: f32,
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
    /// Corners of the solid and cutout layers, one after the other.
    opaque: Vec<Corner>,
    translucent: Vec<Corner>,
    /// First face of each section in each layer, with one more entry for the end.
    pub starts: [Vec<u32>; 3],
    /// Middle of each translucent face, from the lowest corner of the column. None if their order shows nothing.
    pub centers: Vec<[f32; 3]>,
}

impl Expanded {
    pub fn is_empty(&self) -> bool {
        self.opaque.is_empty() && self.translucent.is_empty()
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&*self.opaque) + size_of_val(&*self.translucent)
    }

    /// Translucent faces.
    pub fn translucent_faces(&self) -> u32 {
        (self.translucent.len() / CORNERS) as u32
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
        let faces = |layer: usize| {
            let quads = &mesh.fluids[layer];
            mesh.layers[layer].len() + quads.len() + quads.iter().filter(|quad| is_double(quad)).count()
        };
        let mut opaque = Vec::with_capacity((faces(0) + faces(1)) * CORNERS);
        let mut translucent = Vec::with_capacity(faces(2) * CORNERS);
        let sorted = crate::render::sort_all() || !order_free(&mesh.fluids[2], &mesh.fluid_starts[2]);
        let mut centers = Vec::with_capacity(if sorted { faces(2) } else { 0 });
        let starts = [0, 1, 2].map(|layer| {
            let out = if layer == 2 { &mut translucent } else { &mut opaque };
            let first = out.len();
            let mut starts = Vec::with_capacity(sections + 1);
            for section in 0..sections {
                starts.push(((out.len() - first) / CORNERS) as u32);
                // Block faces are kept by the direction they look at.
                for group in mesh.starts[layer].chunks_exact(sections + 1).take(BUCKETS) {
                    for face in &mesh.layers[layer][group[section] as usize..group[section + 1] as usize] {
                        out.extend(self.block_face(face, shade, section));
                    }
                }
                let quads = &mesh.fluid_starts[layer];
                for quad in &mesh.fluids[layer][quads[section] as usize..quads[section + 1] as usize] {
                    let sides = [Some(*quad), is_double(quad).then(|| back_face(quad))];
                    for side in sides.iter().flatten() {
                        out.extend(self.quad(side, section));
                        if layer == 2 && sorted {
                            centers.push(quad_center(&side.corners));
                        }
                    }
                }
            }
            starts.push(((out.len() - first) / CORNERS) as u32);
            starts
        });
        Expanded { stamp: self.stamp, opaque, translucent, starts, centers }
    }

    /// The four corners of a block face.
    fn block_face(&self, face: &Face, shade: &[f32; 6], section: usize) -> [Corner; CORNERS] {
        if let Some(quad) = offset_face_quad(&self.tables, &self.offsets, face, shade) {
            return self.quad(&quad, section);
        }
        let [place, _, tint, light_a, light_b, grays] = *face;
        let quad = &self.tables.models.quads[quad_of(face) as usize];
        let height = ((place >> 8) & 0xfff) as i32 - section as i32 * 16;
        let block = [(place & 15) as f32, height as f32, ((place >> 4) & 15) as f32];
        let lights = [light_a, light_a >> 16, light_b, light_b >> 16];
        let shade = shade[quad.shade_dir as usize];
        std::array::from_fn(|i| Corner {
            position: std::array::from_fn(|axis| block[axis] + quad.pos[i][axis]),
            color: rgba(vertex_color((grays >> (i * 8)) as u8, shade, tint)),
            uv: self.uv(quad.texture, quad.uv[i]),
            light: levels(lights[i] as u16),
        })
    }

    /// Those of a face that carries them.
    fn quad(&self, quad: &FluidQuad, section: usize) -> [Corner; CORNERS] {
        let bottom = (section * 16) as f32;
        std::array::from_fn(|i| {
            let [x, y, z, u, v] = quad.corners[i];
            Corner {
                position: [x, y - bottom, z],
                color: rgba(quad.colors[i]),
                uv: self.uv(quad.texture & !DOUBLE_FACE, [u, v]),
                light: levels(quad.light[i]),
            }
        })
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

fn rgba(argb: u32) -> [u8; 4] {
    let [b, g, r, a] = argb.to_le_bytes();
    [r, g, b, a]
}

fn levels(light: u16) -> [i16; 2] {
    [(light & 0xff) as i16, (light >> 8) as i16]
}

/// Faces that a place can tell apart in a page: the page is in the bits above.
const PAGE_SHIFT: u32 = 21;
const PAGE_BYTES: Range<u64> = 4 << 20..128 << 20;

/// Buffer shared by columns, by faces.
struct Page {
    corners: wgpu::Buffer,
    /// Translucent layer: indices of its faces, at the same places, numbered from the first corner of the column.
    order: Option<wgpu::Buffer>,
    free: Arena,
    held: u32,
}

/// Pages of the opaque layers, or of the translucent one. Each new one holds as much as all those before, for there to
/// be few of them; one that nothing is in any more goes away.
struct Pages {
    translucent: bool,
    pages: Vec<Option<Page>>,
}

impl Pages {
    fn new(translucent: bool) -> Pages {
        Pages { translucent, pages: Vec::new() }
    }

    fn face_bytes(&self) -> u64 {
        FACE_BYTES + if self.translucent { FACE_INDEX_BYTES } else { 0 }
    }

    /// Room for `faces` faces; `None`: more than a buffer holds, or none.
    fn take(&mut self, device: &wgpu::Device, faces: u32) -> Option<u32> {
        if faces == 0 {
            return None;
        }
        for (rank, page) in self.pages.iter_mut().enumerate() {
            let Some(page) = page else { continue };
            if let Some(at) = page.free.alloc(faces) {
                page.held += faces;
                return Some((rank as u32) << PAGE_SHIFT | at);
            }
        }
        let most = (device.limits().max_buffer_size / FACE_BYTES).min(1 << PAGE_SHIFT) as u32;
        let so_far: u32 = self.pages.iter().flatten().map(|page| page.free.capacity).sum();
        let [least, enough] = [PAGE_BYTES.start, PAGE_BYTES.end].map(|bytes| (bytes / FACE_BYTES) as u32);
        let room = so_far.clamp(least, enough).max(faces).min(most);
        if faces > room {
            eprintln!("terrain for the shaders of packs: a column of {faces} faces is not drawn");
            return None;
        }
        let buffer = |label, bytes, usage| {
            let read_by_tests = if cfg!(test) { wgpu::BufferUsages::COPY_SRC } else { wgpu::BufferUsages::empty() };
            let usage = usage | wgpu::BufferUsages::COPY_DST | read_by_tests;
            let size = u64::from(room) * bytes;
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
        };
        let mut free = Arena::new(room);
        let at = free.alloc(faces)?;
        let page = Page {
            corners: buffer("terrain for the shaders of packs", FACE_BYTES, wgpu::BufferUsages::VERTEX),
            order: self.translucent.then(|| {
                buffer("translucent faces for the shaders of packs", FACE_INDEX_BYTES, wgpu::BufferUsages::INDEX)
            }),
            free,
            held: faces,
        };
        let rank = self.pages.iter().position(Option::is_none).unwrap_or(self.pages.len());
        if rank == self.pages.len() {
            self.pages.push(None);
        }
        self.pages[rank] = Some(page);
        Some((rank as u32) << PAGE_SHIFT | at)
    }

    fn give_back(&mut self, (at, faces): (u32, u32)) {
        let (rank, at) = split(at);
        let Some(place) = self.pages.get_mut(rank).filter(|_| faces > 0) else { return };
        let Some(page) = place else { return };
        page.free.release(at, faces);
        page.held -= faces;
        if page.held == 0 {
            *place = None;
        }
    }

    fn page(&self, rank: usize) -> Option<&Page> {
        self.pages.get(rank)?.as_ref()
    }

    /// Bytes that the faces take, and those of the buffers.
    fn bytes(&self) -> [u64; 2] {
        let pages = self.pages.iter().flatten();
        pages.fold([0; 2], |[held, all], page| {
            let bytes = |faces: u32| u64::from(faces) * self.face_bytes();
            [held + bytes(page.held), all + bytes(page.free.capacity)]
        })
    }
}

/// Page, then place in it.
fn split(at: u32) -> (usize, u32) {
    ((at >> PAGE_SHIFT) as usize, at & ((1 << PAGE_SHIFT) - 1))
}

/// Where a column is: first face and count, of the solid and cutout layers together, then of the translucent one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    opaque: (u32, u32),
    pub translucent: (u32, u32),
}

impl Place {
    pub fn faces(self) -> u32 {
        self.opaque.1 + self.translucent.1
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

/// Draws that follow one another from the same page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Batch {
    page: usize,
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
    pages: [Pages; 2],
    /// Faces that these indices go for, those of the opaque layers.
    in_order: (u32, wgpu::Buffer),
    /// Sections drawn, those of a column together, and the first one of each column.
    sections: Vec<Section>,
    columns: Vec<((i32, i32), u32)>,
    placed: FrameBuffer,
    /// By layer: page and command.
    listed: [Vec<(usize, Command)>; 3],
    commands: Vec<Command>,
    sent: FrameBuffer,
    batches: [Vec<Batch>; 3],
    /// A section showed only a share of itself in the last frame.
    fading: bool,
    held: [Option<Held>; Part::COUNT],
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
            pages: [Pages::new(false), Pages::new(true)],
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
        let layers = [(&column.opaque, &mut place.opaque), (&column.translucent, &mut place.translucent)];
        for ((corners, place), pages) in layers.into_iter().zip(&mut self.pages) {
            let faces = (corners.len() / CORNERS) as u32;
            let Some(at) = pages.take(&self.device, faces) else { continue };
            *place = (at, faces);
            let (rank, first) = split(at);
            if let Some(page) = pages.page(rank) {
                up.write(queue, &page.corners, u64::from(first) * FACE_BYTES, bytemuck::cast_slice(corners));
            }
        }
        if place.translucent.1 > 0 {
            self.send_order((queue, up), place.translucent.0, &order());
        }
        place
    }

    /// Sends the order of translucent faces, given by their ranks in their column, for the places from `at` on.
    pub fn send_order(&self, (queue, up): (&wgpu::Queue, &mut Uploader), at: u32, order: &[u32]) {
        let (rank, first) = split(at);
        let Some(buffer) = self.pages[1].page(rank).and_then(|page| page.order.as_ref()) else { return };
        let corners = order.iter().flat_map(|face| [0, 1, 2, 2, 3, 0].map(|corner| face * 4 + corner));
        let indices: Vec<u32> = corners.collect();
        up.write(queue, buffer, u64::from(first) * FACE_INDEX_BYTES, bytemuck::cast_slice(&indices));
    }

    pub fn give_back(&mut self, place: Place) {
        let [opaque, translucent] = &mut self.pages;
        opaque.give_back(place.opaque);
        translucent.give_back(place.translucent);
    }

    pub fn clear(&mut self) {
        self.pages.iter_mut().for_each(|pages| pages.pages.clear());
        self.begin_lists();
        self.batches = Default::default();
    }

    /// Bytes on the card that the faces take, and those of the buffers.
    pub fn bytes(&self) -> [u64; 2] {
        let [[a, b], [c, d]] = self.pages.each_ref().map(Pages::bytes);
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
        let rank = self.sections.len() as u32;
        let solid = starts[0].last().copied().unwrap_or(0);
        let mut drawn = 0;
        for layer in 0..3 {
            let of_layer = faces(layer);
            if of_layer.is_empty() {
                continue;
            }
            let ((at, held), before) =
                if layer == 2 { (place.translucent, 0) } else { (place.opaque, if layer == 1 { solid } else { 0 }) };
            if held == 0 {
                continue;
            }
            let (page, first) = split(at);
            let count = of_layer.end - of_layer.start;
            let (first_index, base_vertex) = if layer == 2 {
                ((first + of_layer.start) * INDICES, first * CORNERS as u32)
            } else {
                if count > self.in_order.0 {
                    self.in_order = quad_indices(&self.device, count.next_power_of_two());
                }
                (0, (first + before + of_layer.start) * CORNERS as u32)
            };
            let command = Command {
                indices: count * INDICES,
                instances: 1,
                first_index,
                base_vertex: base_vertex as i32,
                first_instance: rank,
            };
            self.listed[layer].push((page, command));
            drawn += count;
        }
        if drawn > 0 {
            if self.columns.last().is_none_or(|(last, _)| *last != column) {
                self.columns.push((column, rank));
            }
            let origin = [column.0 * 16, min_y + section as i32 * 16, column.1 * 16];
            self.sections.push(Section { origin, visibility: 0.0 });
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
                listed.sort_by_key(|(page, _)| *page);
            }
            batches.clear();
            for draws in listed.chunk_by(|a, b| a.0 == b.0) {
                let (first, count) = (self.commands.len() as u32, draws.len() as u32);
                batches.push(Batch { page: draws[0].0, first, count });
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

    /// Draws a part. Changes the pipeline, the group 0, the first two vertex buffers and the index buffer. `indirect`: the
    /// card may read the commands with their first instance.
    pub fn draw(&self, draws: &Draws, part: Part, indirect: bool, pass: &mut wgpu::RenderPass<'_>) {
        let batches = &self.batches[part.layer()];
        let (Some(held), Some(placed), Some(sent)) =
            (&self.held[part.index()], self.placed.buffer(), self.sent.buffer())
        else {
            return;
        };
        if batches.is_empty() {
            return;
        }
        draws.bind(held, pass);
        pass.set_vertex_buffer(1, placed.slice(..));
        let pages = &self.pages[usize::from(part.layer() == 2)];
        for batch in batches {
            let Some(page) = pages.page(batch.page) else { continue };
            pass.set_vertex_buffer(0, page.corners.slice(..));
            let indices = page.order.as_ref().unwrap_or(&self.in_order.1);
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
    /// levels, the same one from one frame to the next.
    pub fn record_terrain(&mut self, view: &View<'_>, levels: &wgpu::Texture) {
        let Some(anisotropy) = self.terrain.as_ref().map(|terrain| terrain.anisotropy) else { return };
        let levels = self.levels(levels);
        let Some(pencils) = self.pencils(Family::Terrain) else { return };
        let Some((atlas, image)) = pencils.atlases.and_then(|atlases| atlases.get(BLOCKS)) else { return };
        let atlas = [atlas.width as i32, atlas.height as i32];
        let Pencils { pipelines, draws, .. } = pencils;
        draws.set(Block::Fog(Some(view.fog)));
        draws.set(Block::Terrain { model_view: view.rotation, atlas });
        let smooth =
            Sampling { smooth_when_small: true, smooth_when_large: true, mipmaps: true, repeat: false, anisotropy };
        let textures = [
            Texture { name: "Sampler0", view: image, sampling: smooth },
            Texture { name: "Sampler2", view: &levels, sampling: LEVELS },
        ];
        let translucent = pipelines.get("translucent_terrain_multidraw");
        let stages = translucent.and_then(|pipeline| pipeline.stages.get()).filter(|_| draws.in_stages());
        let mut held: [Option<Held>; Part::COUNT] = Default::default();
        let mut hold = |part: Part, pipeline: Option<&Arc<PackPipeline>>| {
            held[part.index()] = pipeline.and_then(|pipeline| draws.hold(pipeline, &textures));
        };
        hold(Part::Solid, pipelines.get("solid_terrain_multidraw"));
        hold(Part::Cutout, pipelines.get("cutout_terrain_multidraw"));
        match stages {
            Some(stages) => {
                for (stage, pipeline) in Stage::ALL.into_iter().zip(stages) {
                    hold(Part::Stage(stage), Some(pipeline));
                }
            }
            None => hold(Part::Translucent, translucent),
        }
        if let Some(terrain) = &mut self.terrain {
            terrain.held = held;
        }
    }
}

#[cfg(test)]
#[path = "tests_ecarts_sh17.rs"]
mod tests_ecarts_sh17;
