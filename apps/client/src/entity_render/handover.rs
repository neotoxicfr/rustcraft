//! The entities for the shaders of the packs (`pack_shaders/entities.rs`): the instances that the game draws with its
//! programs of the entities are taken out of our batches, and their faces placed here like it places them, by the
//! matrices of their parts. Nothing of this exists while the packs replace none of these programs.

use hashbrown::HashMap;

use super::*;
use crate::pack_shaders::atlas::Atlases;
use crate::pack_shaders::draws::{Layer, Phase, Sampling};
use crate::pack_shaders::entities::{
    self as materials, Image, Images, Look, Material, Reader, Stage, View, file_of, glint_matrix, sampling_of,
    sprite_of,
};
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::vertices::Vertex;

/// Parts of the frame, as [`EntityRenderer::build_batches`] cuts it, then the silhouettes.
const WORLD: usize = 0;
const HAND: usize = 1;
const EYES: usize = 2;
const SCREEN: usize = 3;
const SILHOUETTES: usize = 4;

/// Rectangle of the instances whose vertices carry places in the sheet themselves.
const PLACED_BY_FACE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[derive(Default)]
pub(super) struct Handover {
    /// Instances of the frame, by part.
    taken: [Vec<Taken>; 5],
    silhouettes: bool,
    /// How far the glint went, in images.
    pub glint: [f32; 2],
    /// Images met so far, and those found under a pixel of the sheet by what reads it.
    images: Vec<Known>,
    under: HashMap<([u32; 2], Reader), Option<usize>>,
    on_card: Option<Images>,
    lightmap: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// Atlases that the images were looked up in.
    stamp: u32,
    /// Faces of the models: ours are on the card only.
    models: HashMap<usize, BakedLayer>,
    /// By first vertex: rank of the model, kind of the special item.
    model_at: HashMap<u32, usize>,
    special_at: HashMap<u32, u16>,
}

struct Known {
    name: String,
    /// In the sheet.
    rect: [f32; 4],
    reader: Reader,
    made: Option<Image>,
    /// Its pixels changed in the sheet since it was made.
    stale: bool,
}

#[derive(Clone, Copy)]
struct Taken {
    /// Source of its vertices, without the rank.
    src: u8,
    first: u32,
    count: u32,
    inst: Instance,
    material: Material,
    /// `None`: a face at a time.
    image: Option<usize>,
    /// Among what lies at the same place.
    order: u8,
    /// The distance of its material is already in its matrices.
    placed: bool,
}

/// What tells the materials of the instances.
pub(super) struct Clues<'a> {
    pub atlas: &'a crate::entity_atlas::EntityAtlas,
    pub layers: &'a [GpuLayer],
    pub specials: &'a HashMap<Vec<u32>, Vec<SpecialGroup>>,
    /// First vertex of the meshes of the frames.
    pub frames: &'a [u32],
}

/// Faces that are drawn together.
struct Piece {
    key: Key,
    order: u8,
    /// From the eye, squared.
    distance: f32,
    vertices: std::ops::Range<usize>,
}

/// What two pieces of the same draw share.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    material: Material,
    image: usize,
    mask: Option<usize>,
    /// How far the image is moved.
    moved: [f32; 2],
}

/// The game draws a plain colour of the image with the patterns, over the cloth or the wood that has the other name.
fn is_pattern(name: &str) -> bool {
    let path = name.split_once(':').map_or(name, |(_, path)| path);
    path.strip_prefix("entity/banner/").is_some_and(|n| n != "banner_base")
        || path.strip_prefix("entity/shield/").is_some_and(|n| !matches!(n, "shield_base" | "shield_base_nopattern"))
}

/// Material of a model of the entities, and whether its matrices already place it nearer.
fn of_model(layer: &str, equipment: bool, pass: usize, light: u32, image: &str) -> Option<(Material, bool)> {
    const ARMOR: [&str; 4] = ["#helmet", "#chestplate", "#leggings", "#boots"];
    let worn = equipment || ARMOR.iter().any(|piece| layer.ends_with(piece)) || layer.starts_with("minecraft:elytra");
    let glint = light >> 16 & 3;
    let near = |material| Some((material, true));
    let plain = |material| Some((material, false));
    match pass {
        0 if image.starts_with("#trim:") => {
            near(if crate::item_regs::is_decal(image) { Material::WornDecal } else { Material::Worn })
        }
        0 if worn => near(if glint != 0 { Material::WornGlint } else { Material::Worn }),
        // Without a downloaded skin, like the skulls of the blocks.
        0 if SKULLS.iter().any(|skull| skull.1 == layer) && image.starts_with("entity/") => {
            near(Material::CutoutNearer)
        }
        // The box of the same images is not: it stays where it is.
        0 if layer == "minecraft:shulker#main" => plain(Material::CutoutNearer),
        0 => plain(Material::Cutout),
        1 if worn => near(Material::Cracks),
        1 if light & LIGHT_EMISSIVE != 0 => plain(Material::Emissive),
        1 if light & LIGHT_SCROLL != 0 => plain(Material::Wind),
        1 | PASS_TRANSLUCENT_SOLID if is_pattern(image) => plain(Material::Pattern),
        1 => plain(Material::Translucent),
        2 => plain(Material::Eyes),
        3 => plain(Material::WaterMask),
        5 => plain(Material::Dissolving),
        6 if glint == 3 => near(Material::TrimGlint),
        6 => plain(Material::ShieldGlint),
        7 => plain(Material::Swirl),
        PASS_CUTOUT_CULL => plain(Material::CutoutCulled),
        PASS_SOLID if glint != 0 => plain(Material::SolidGlint),
        PASS_SOLID => plain(Material::Solid),
        PASS_TRANSLUCENT_CULL => plain(Material::TranslucentCulled),
        _ => None,
    }
}

/// Material of a special item (`kind`: rank in `item_special.rs`, from 1).
fn of_special(kind: u16, pass: usize, light: u32, image: &str) -> Material {
    let glint = light >> 16 & 3 != 0;
    match kind {
        _ if pass == 6 => Material::ShieldGlint,
        _ if is_pattern(image) => Material::Pattern,
        1 => Material::CutoutNearer,
        2 => Material::Translucent,
        5 => Material::CutoutCulled,
        6 | 10 => Material::Cutout,
        _ if glint => Material::SolidGlint,
        _ => Material::Solid,
    }
}

/// What reads the images of a model of the entities. `screen`: the interface does.
fn reader_of_model(layer: &str, screen: bool) -> Reader {
    match layer {
        "minecraft:book#main" if screen => Reader::ScreenBook,
        name if name.contains("shulker_box") => Reader::ShulkerBox,
        _ => Reader::Other,
    }
}

/// What reads the images of a special item (`kind`: see [`of_special`]).
fn reader_of_special(kind: u16) -> Reader {
    if kind == 6 { Reader::ShulkerBox } else { Reader::Other }
}

impl Handover {
    /// The sheet has other pixels at the place `rect` of an image.
    pub fn rewritten(&mut self, rect: [f32; 4]) {
        self.images.iter_mut().filter(|known| known.rect == rect).for_each(|known| known.stale = true);
    }

    pub fn clear(&mut self) {
        self.taken.iter_mut().for_each(Vec::clear);
        self.silhouettes = false;
    }

    /// Even once they are recorded.
    pub fn has_silhouettes(&self) -> bool {
        self.silhouettes
    }

    /// What it took is drawn with these.
    #[cfg(test)]
    pub fn materials(&self) -> std::collections::BTreeSet<Material> {
        self.taken.iter().flatten().map(|taken| taken.material).collect()
    }

    /// Takes the instance if the game draws it with its programs of the entities: not the items, the blocks, the maps,
    /// the lightning.
    pub fn take(
        &mut self,
        known: &Clues<'_>,
        part: usize,
        pass: usize,
        (src, first, count, inst): (u8, u32, u32, Instance),
    ) -> bool {
        // Same numbers as the quads at the head of the object meshes: a quad facing the eye, then a tile of a painting.
        const QUAD: u32 = 0;
        const PAINTING: std::ops::Range<u32> = 6..42;
        let (src, rank) = (src & 15, src >> 4);
        let (material, placed, reader);
        let mut inside_out = false;
        if src == 0 {
            let Some(model) = self.model(known.layers, first) else { return false };
            let layer = &known.layers[model];
            inside_out = layer.name.starts_with("minecraft:sulfur_cube");
            reader = reader_of_model(&layer.name, part == SCREEN);
            let image = self.find(known.atlas, middle(inst.rect), reader);
            let name = image.map_or("", |image| self.images[image].name.as_str());
            let Some(found) = of_model(&layer.name, layer.equipment, pass, inst.light, name) else { return false };
            (material, placed) = found;
        } else if first == QUAD {
            reader = Reader::Other;
            placed = false;
            material = match pass {
                0 => Material::Cutout,
                1 => Material::Translucent,
                PASS_CUTOUT_CULL => Material::CutoutCulled,
                _ => return false,
            };
        } else if PAINTING.contains(&first) || known.frames.contains(&first) {
            (material, placed, reader) = (Material::SolidBehind, true, Reader::Other);
        } else if let Some(kind) = self.special(known.specials, first) {
            reader = reader_of_special(kind);
            placed = false;
            let image = self.find(known.atlas, middle(inst.rect), reader);
            let name = image.map_or("", |image| self.images[image].name.as_str());
            material = of_special(kind, pass, inst.light, name);
        } else {
            return false;
        }
        let image = if inst.rect == PLACED_BY_FACE { None } else { self.find(known.atlas, middle(inst.rect), reader) };
        // What blends is drawn by its order in the game, the bodies then what they wear or what shines on them; the
        // inside of a sulfur cube comes before the bodies. What does not blend follows what lies at the same place.
        let last = self.taken[part].last();
        let above = last.filter(|last| (last.src, last.first, last.inst.base) == (src, first, inst.base));
        let order = match material.stage() {
            Stage::Solid => {
                above.filter(|last| last.material.stage() == Stage::Solid).map_or(rank, |last| last.order + 1)
            }
            _ => rank.min(1) + u8::from(!inside_out),
        };
        self.taken[part].push(Taken {
            src,
            first,
            count,
            inst,
            material,
            image,
            order,
            placed: placed && part != SCREEN,
        });
        true
    }

    /// Takes a silhouette of a glowing entity, whatever it is of. `pass`: the one that draws what it is of.
    pub fn take_silhouette(
        &mut self,
        known: &Clues<'_>,
        pass: usize,
        (src, first, count, inst): (u8, u32, u32, Instance),
    ) {
        let material = if silhouette_is_culled(pass) { Material::ShapeCulled } else { Material::Shape };
        // A face of a moving block has the light of its corners there, and its vertices their place in the sheet.
        let rect = if inst.light & LIGHT_CORNERS != 0 { PLACED_BY_FACE } else { inst.rect };
        let reader = if src == 0 {
            self.model(known.layers, first).map(|model| reader_of_model(&known.layers[model].name, false))
        } else {
            self.special(known.specials, first).map(reader_of_special)
        };
        let reader = reader.unwrap_or(Reader::Other);
        let image = if rect == PLACED_BY_FACE { None } else { self.find(known.atlas, middle(rect), reader) };
        let inst = Instance { rect, light: 0xf0f0, overlay: 10 << 16, ..inst };
        self.silhouettes = true;
        self.taken[SILHOUETTES].push(Taken { src, first, count, inst, material, image, order: 0, placed: false });
    }

    /// Rank of the model whose vertices start there.
    fn model(&mut self, layers: &[GpuLayer], first: u32) -> Option<usize> {
        if let Some(model) = self.model_at.get(&first) {
            return Some(*model);
        }
        let model = layers.iter().position(|layer| layer.first == first && layer.count > 0)?;
        self.model_at.insert(first, model);
        Some(model)
    }

    /// Kind of the special item whose vertices start there.
    fn special(&mut self, specials: &HashMap<Vec<u32>, Vec<SpecialGroup>>, first: u32) -> Option<u16> {
        if let Some(kind) = self.special_at.get(&first) {
            return Some(*kind).filter(|kind| *kind != 0);
        }
        let of = specials.iter().find(|(_, groups)| groups.iter().any(|group| group.first == first));
        let kind = of.and_then(|(key, _)| Some(*key.first()? as u16));
        self.special_at.insert(first, kind.unwrap_or(0));
        kind
    }

    /// Image under a pixel of the sheet.
    fn find(&mut self, atlas: &crate::entity_atlas::EntityAtlas, pixel: [f32; 2], reader: Reader) -> Option<usize> {
        let key = (pixel.map(|c| c.max(0.0) as u32), reader);
        if let Some(found) = self.under.get(&key) {
            return *found;
        }
        let found = atlas.at(pixel).map(|(name, rect)| {
            let same = |known: &Known| known.rect == rect && known.reader == reader;
            self.images.iter().position(same).unwrap_or_else(|| {
                self.images.push(Known { name: name.to_owned(), rect, reader, made: None, stale: false });
                self.images.len() - 1
            })
        });
        self.under.insert(key, found);
        found
    }
}

/// Middle of a rectangle of the sheet, turned over or not.
fn middle([x, y, w, h]: [f32; 4]) -> [f32; 2] {
    [x + w / 2.0, y + h / 2.0]
}

/// What gives the images: the atlases of the game, or our sheet.
struct Source<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    atlases: Option<&'a Atlases>,
    atlas: &'a crate::entity_atlas::EntityAtlas,
    copies: Option<wgpu::CommandEncoder>,
}

impl Handover {
    /// Puts an image on the card, the first time or once its pixels changed.
    fn make(&mut self, image: usize, from: &mut Source<'_>) {
        let known = &mut self.images[image];
        let stale = std::mem::take(&mut known.stale);
        if known.made.is_some() && !stale {
            return;
        }
        let of_atlas = sprite_of(&known.name, known.reader).and_then(|(atlas, sprite)| {
            let (atlas, view) = from.atlases?.get(atlas)?;
            let place = atlas.uv(atlas.sprite(&sprite));
            Some(Image { view: view.clone(), sampling: Sampling::default(), place })
        });
        // An atlas plays its animations itself.
        let copied = known.made.take();
        known.made = of_atlas.or_else(|| {
            let device = from.device;
            let copies = from.copies.get_or_insert_with(|| device.create_command_encoder(&Default::default()));
            if let Some(made) = copied {
                // The same texture: what is bound to it stays.
                Images::cut_again(copies, from.atlas.sheet()?, known.rect, &made);
                return Some(made);
            }
            let meta = file_of(&known.name).and_then(|file| from.atlas.assets()?.read(&format!("{file}.mcmeta")));
            let trim = known.name.starts_with("#trim:");
            let images = self.on_card.get_or_insert_with(|| Images::new(device, from.queue));
            Some(images.cut(device, copies, from.atlas.sheet()?, known.rect, (trim, sampling_of(meta.as_deref()))))
        });
    }
}

/// Faces of the frame on their way to the card.
#[derive(Default)]
struct Faces {
    vertices: Vec<Vertex>,
    pieces: Vec<Piece>,
}

impl Faces {
    fn piece(&mut self, key: Key, order: u8, distance: f32, vertices: impl IntoIterator<Item = Vertex>) {
        let start = self.vertices.len();
        self.vertices.extend(vertices);
        let end = self.vertices.len();
        match self.pieces.last_mut() {
            _ if start == end => {}
            Some(last) if last.key == key && (last.order, last.distance) == (order, distance) => {
                last.vertices.end = end
            }
            _ => self.pieces.push(Piece { key, order, distance, vertices: start..end }),
        }
    }
}

/// Two numbers of 16 bits.
fn halves(word: u32) -> [i16; 2] {
    [word as u16 as i16, (word >> 16) as u16 as i16]
}

const NO_OVERLAY: [i16; 2] = [0, 10];

impl EntityRenderer {
    /// The entities are drawn by the shaders of the packs from the next upload on, or by ours.
    pub(crate) fn hand_over(&mut self, to_the_packs: bool) {
        if to_the_packs != self.for_packs.is_some() {
            self.for_packs = to_the_packs.then(Default::default);
        }
    }

    /// Records what the last upload left to the packs. `lightmap`: colours of the light levels; `views`: what the world,
    /// the hand, the totem and the screens are seen through. Starts a batch for each after the world.
    pub(crate) fn record_for_packs(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        packs: &mut PackShaders,
        lightmap: &wgpu::Texture,
        views: [Option<View<'_>>; 4],
    ) {
        let Some(mut kept) = self.for_packs.take() else { return };
        let stamp = packs.atlases.as_ref().map_or(0, |atlases| atlases.stamp);
        if kept.stamp != stamp {
            kept.stamp = stamp;
            // Its place in the atlas is no longer the same.
            kept.images.iter_mut().for_each(|image| image.made = None);
            kept.on_card = None;
        }
        // The glints, first of all: they go with other images.
        let glints = ["#glint", "#glint_armor"].map(|name| {
            let rect = self.atlas.placed(name)?;
            kept.find(&self.atlas, middle(rect), Reader::Other)
        });
        kept.on_card.get_or_insert_with(|| Images::new(device, queue));
        let seen = || (lightmap.clone(), lightmap.create_view(&Default::default()));
        // The same view from one frame to the next: the bindings are kept by it.
        let lightmap = match kept.lightmap.take() {
            Some(known) if known.0 == *lightmap => known,
            _ => seen(),
        };
        let mut faces = Faces::default();
        for (part, view) in views.iter().enumerate() {
            let Some(view) = view else { continue };
            if part != WORLD {
                packs.draws.new_batch();
            }
            packs.draws.set_rows(view.rows);
            for part in [Some(part), (part == WORLD).then_some(SILHOUETTES)].into_iter().flatten() {
                faces.vertices.clear();
                faces.pieces.clear();
                let (atlases, atlas) = (packs.atlases.as_ref(), &self.atlas);
                let mut from = Source { device, queue, atlases, atlas, copies: None };
                self.place_faces(&mut kept, &mut from, part, view, &mut faces);
                for glint in glints.into_iter().flatten() {
                    kept.make(glint, &mut from);
                }
                if let Some(copies) = from.copies {
                    queue.submit([copies.finish()]);
                }
                record(&kept, packs, &lightmap.1, (part, view), glints, &mut faces);
            }
        }
        packs.draws.set_rows(None);
        kept.lightmap = Some(lightmap);
        self.for_packs = Some(kept);
    }

    /// Draws a part of the frame, or a half of it, with the shaders of the packs, around what they leave us, like in the
    /// game: what does not blend, what blends, then the translucent items. `camera`: group 0 for our own.
    pub(crate) fn draw_with_packs(
        &self,
        packs: &PackShaders,
        (part, asked): (usize, Half),
        camera: &wgpu::BindGroup,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        let replay = |stage, pass: &mut _| packs.draws.replay(Family::Entities, layer(part, stage), pass);
        for (stage, half) in [(Stage::Solid, Half::Solid), (Stage::Translucent, Half::Blended)] {
            if asked != Half::Both && asked != half {
                continue;
            }
            replay(stage, pass);
            pass.set_bind_group(0, camera, &[]);
            self.draw_batches(pass, part, half);
        }
        if part == WORLD && asked != Half::Solid {
            replay(Stage::Last, pass);
        }
    }

    /// Vertices of the world that the last upload left to the packs, by four.
    #[cfg(test)]
    pub(super) fn vertices_for_packs(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        view: &View<'_>,
    ) -> Vec<Vertex> {
        let mut kept = self.for_packs.take().expect("handed over");
        kept.on_card = Some(Images::new(device, queue));
        let mut from = Source { device, queue, atlases: None, atlas: &self.atlas, copies: None };
        let mut faces = Faces::default();
        self.place_faces(&mut kept, &mut from, WORLD, view, &mut faces);
        self.for_packs = Some(kept);
        faces.vertices
    }

    /// Faces of a part of the frame, in the order they were placed.
    fn place_faces(&self, kept: &mut Handover, from: &mut Source<'_>, part: usize, view: &View<'_>, faces: &mut Faces) {
        if part == WORLD {
            self.place_shadows(kept, from, view, faces);
        }
        let mut list = std::mem::take(&mut kept.taken[part]);
        for taken in list.drain(..) {
            let Taken { src, first, count, inst, material, image, order, placed } = taken;
            let nearer = if placed { material.distance() } else { 1.0 };
            let at = |m: &PartMat, p: [f32; 3]| (blocks::part_point(m, Vec3::from(p) / 16.0) - view.eye) / nearer;
            let part_of = |i: usize| self.mats.get(inst.base as usize + i).filter(|m| m.m[3][3] != 0.0);
            let moves = matches!(material, Material::Wind | Material::Swirl);
            let eaten = material == Material::Dissolving;
            let [u, v] = [inst.overlay & 0xffff, inst.overlay >> 16];
            let moved = if moves { [u, v].map(|c| c as f32 / 65535.0) } else { [0.0; 2] };
            let mask = eaten.then(|| {
                let [x, y] = halves(inst.overlay).map(f32::from);
                kept.find(from.atlas, [inst.rect[0] + x + 0.5, inst.rect[1] + y + 0.5], Reader::Other)
            });
            let look = Vertex {
                color: inst.color.to_le_bytes(),
                overlay: if moves || eaten { NO_OVERLAY } else { halves(inst.overlay) },
                light: [(inst.light & 0xff) as i16, (inst.light >> 8 & 0xff) as i16],
                ..Default::default()
            };
            let models = &self.source.entity_models;
            let model = (src == 0).then(|| kept.model(&self.layers, first)).flatten();
            if let Some(model) = model.filter(|model| !kept.models.contains_key(model)) {
                let Some(shape) = models.get(model) else { continue };
                kept.models.insert(model, bake_layer(shape));
            }
            // Of its first part, the pose of the whole but for what the animation moves.
            let origin = (0..64).find_map(part_of).map_or(Vec3::ZERO, |m| blocks::part_point(m, Vec3::ZERO));
            let distance = if view.flat { 0.0 } else { origin.distance_squared(view.eye) };
            for image in image.into_iter().chain(mask.flatten()) {
                kept.make(image, from);
            }
            // Nothing is drawn of an image that is not there.
            let mut face = |kept: &mut Handover, corners: [([f32; 3], [f32; 2]); 4], normal: [f32; 3], m: &PartMat| {
                let [x, y, w, h] = inst.rect;
                let pixels = corners.map(|(_, uv)| [x + uv[0] * w, y + uv[1] * h]);
                let of_face = |kept: &mut Handover| {
                    let across = |i: usize| (pixels[0][i] + pixels[2][i]) / 2.0;
                    kept.find(from.atlas, [across(0), across(1)], Reader::Other)
                };
                let Some(image) = image.or_else(|| of_face(kept)) else { return };
                kept.make(image, from);
                let known = &kept.images[image];
                let Some(made) = &known.made else { return };
                let [left, top, width, height] = known.rect;
                let whole = inst.rect == known.rect;
                let uv = |i: usize| {
                    let [px, py] = pixels[i];
                    made.uv(if whole { corners[i].1 } else { [(px - left) / width, (py - top) / height] })
                };
                let normal = blocks::part_normal(m, Vec3::from(normal)).normalize_or_zero().to_array();
                let key = Key { material, image, mask: mask.flatten(), moved };
                let corner = |i: usize| Vertex { position: at(m, corners[i].0).to_array(), uv: uv(i), normal, ..look };
                faces.piece(key, order, distance, [0, 1, 2, 3].map(corner));
            };
            if let Some(model) = model {
                let shape = kept.models.remove(&model).expect("just made");
                for (i, piece) in shape.parts.iter().enumerate() {
                    let Some(m) = part_of(i) else { continue };
                    for quad in &piece.quads {
                        face(kept, std::array::from_fn(|k| (quad.pos[k], quad.uv[k])), quad.normal, m);
                    }
                }
                kept.models.insert(model, shape);
            } else if src != 0 {
                let vertices = self.item_verts.get(first as usize..(first + count) as usize).unwrap_or_default();
                for six in vertices.as_chunks::<6>().0 {
                    let Some(m) = part_of(six[0].part as usize) else { continue };
                    face(kept, [0, 1, 2, 5].map(|k| (six[k].pos, six[k].uv)), six[0].normal, m);
                }
            }
        }
        // Its storage serves again.
        kept.taken[part] = list;
        if part == WORLD {
            self.place_beams(kept, from, view, faces);
        }
    }

    /// Shadows on the ground: a face over each block.
    fn place_shadows(&self, kept: &mut Handover, from: &mut Source<'_>, view: &View<'_>, faces: &mut Faces) {
        let rect = self.atlas.placed("misc/shadow").filter(|_| !self.shadow_verts.is_empty());
        let Some(image) = rect.and_then(|rect| kept.find(&self.atlas, middle(rect), Reader::Other)) else { return };
        kept.make(image, from);
        let Some(made) = &kept.images[image].made else { return };
        let key = Key { material: Material::Shadow, image, mask: None, moved: [0.0; 2] };
        for tile in &self.shadow_verts {
            let corner = |[x, z]: [f32; 2]| {
                let at = [tile.pos[0] + x, tile.pos[2] + z];
                Vertex {
                    position: (Vec3::new(at[0], tile.pos[1], at[1]) - view.eye).to_array(),
                    color: [255, 255, 255, (tile.alpha * 255.0) as u8],
                    uv: made.uv([0, 1].map(|i| (tile.center[i] - at[i]) * tile.inv + 0.5)),
                    overlay: NO_OVERLAY,
                    light: [0xf0; 2],
                    normal: [0.0, 1.0, 0.0],
                    ..Default::default()
                }
            };
            faces.piece(key, 0, f32::INFINITY, [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]].map(corner));
        }
    }

    /// Beams of the crystals and of the guardians: their image goes on past its edges.
    fn place_beams(&self, kept: &mut Handover, from: &mut Source<'_>, view: &View<'_>, faces: &mut Faces) {
        for (list, material) in [(FREE_BEAM, Material::CrystalBeam), (FREE_GBEAM, Material::Cutout)] {
            for six in self.free_verts[list].as_chunks::<6>().0 {
                let Some(image) = kept.find(&self.atlas, middle(six[0].rect), Reader::Other) else { continue };
                kept.make(image, from);
                let Some(made) = &kept.images[image].made else { continue };
                let corner = |i: usize| {
                    let FreeVertex { pos, uv, color, light, normal, .. } = six[i];
                    Vertex {
                        position: (Vec3::from(pos) - view.eye).to_array(),
                        color: color.to_le_bytes(),
                        uv: made.uv(uv),
                        overlay: NO_OVERLAY,
                        light: [(light & 0xff) as i16, (light >> 8 & 0xff) as i16],
                        normal,
                        ..Default::default()
                    }
                };
                faces.piece(Key { material, image, mask: None, moved: [0.0; 2] }, 0, 0.0, [0, 1, 2, 4].map(corner));
            }
        }
    }
}

/// Puts the faces of a part of the frame in the order of the game, and records them.
fn record(
    kept: &Handover,
    packs: &mut PackShaders,
    lightmap: &wgpu::TextureView,
    (part, view): (usize, &View<'_>),
    glints: [Option<usize>; 2],
    Faces { vertices, pieces }: &mut Faces,
) {
    let Some(images) = &kept.on_card else { return };
    pieces.sort_by(|a, b| {
        let (first, then) = (a.key.material.stage(), b.key.material.stage());
        first.cmp(&then).then_with(|| match first {
            // The same draw for all those that can share it.
            Stage::Solid => (a.order, a.key.material, a.key.image).cmp(&(b.order, b.key.material, b.key.image)),
            Stage::Translucent => a.order.cmp(&b.order).then(b.distance.total_cmp(&a.distance)),
            Stage::OnSolid | Stage::Last => std::cmp::Ordering::Equal,
        })
    });
    let made = |image: usize| kept.images[image].made.as_ref();
    let mut together: Vec<Vertex> = Vec::new();
    let same = |a: &Piece, b: &Piece| a.key == b.key && (a.order == b.order || a.key.material.stage() == Stage::Solid);
    for alike in pieces.chunk_by(same) {
        let Key { material, image, mask, moved } = alike[0].key;
        let Some(image) = made(image) else { continue };
        together.clear();
        alike.iter().for_each(|piece| together.extend_from_slice(&vertices[piece.vertices.clone()]));
        let glint = material.glint();
        let texture = match glint {
            Some((repeated, _)) => glint_matrix(kept.glint, repeated),
            None => Mat4::from_translation(Vec3::new(moved[0], moved[1], 0.0)),
        };
        let glint = glint.and_then(|(_, armor)| made(glints[usize::from(armor)]?));
        let look = Look { material, image, mask: mask.and_then(made), glint, texture };
        let layer = layer(part, material.stage());
        materials::draw(packs, layer, view, (images, lightmap), look, &together);
    }
}

fn layer(part: usize, stage: Stage) -> Layer {
    let phase = if stage >= Stage::Translucent { Phase::Translucent } else { Phase::Solid };
    match (part, stage) {
        (WORLD, Stage::Last) => Layer::Last,
        (WORLD, Stage::Translucent) => Layer::Translucent,
        (WORLD, _) => Layer::Solid,
        (HAND, _) => Layer::Hand(phase),
        (EYES, _) => Layer::Eyes(phase),
        (SCREEN, _) => Layer::Screen(phase),
        _ => Layer::Silhouettes,
    }
}
