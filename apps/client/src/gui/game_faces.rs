//! The interface for the shaders of the packs: the shapes of a frame are recorded as the faces of the game, with its
//! corners in their order, its colours of 8 bits, its images, and its scissor instead of our clipping; so is the text
//! (`game_text.rs`). Either stays ours, in its place, if the packs do not replace its programs.

use std::ops::Range;

use glam::{Mat4, Vec3};
use rc_assets::texture::Image;

use super::aside::{Aside, Asides};
use super::game_text::Pages;
use super::{Blend, Gui, NETHER_PORTAL, Scaling, Sprite, Vertex, argb};
use crate::overlays::GuiOverlay;
use crate::pack_shaders::atlas::Atlases;
use crate::pack_shaders::draws::{Draws, Layer, Sampling, Texture, Vertices};
use crate::pack_shaders::gui::{END_IMAGES, ScreenImages};
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::text::Sheet;
use crate::pack_shaders::uniforms::{Block, FrameValues, Transforms};
use crate::pack_shaders::vertices;

/// What a face reads.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reads {
    Nothing,
    /// Rank in [`ScreenImages::list`].
    Image(u32),
    /// The icons of the items.
    Items,
    /// The two images of the portals of the End.
    End,
    /// What was drawn aside.
    Aside(Aside),
    /// What a text shows: glyphs, lines or objects.
    Text(Sheet),
}

/// What the faces of a draw share.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Kind {
    pipeline: &'static str,
    reads: Reads,
    /// Left, top, right, bottom of what can be seen, in units of the interface.
    scissor: Option<[i32; 4]>,
}

/// Something of the frame that is not in our own buffer.
#[derive(Clone, Debug)]
enum Step {
    /// Ranks in [`GameFaces::draws`].
    Faces(Range<usize>),
    Overlays,
    Models,
    Blur,
}

/// The faces of a frame, and what they show.
pub(crate) struct GameFaces {
    pub(super) images: ScreenImages,
    /// Every shape is the packs'; otherwise the sky of the End alone.
    shapes: bool,
    /// So is every text of the screens.
    pub(super) text: bool,
    /// So may be those of the world.
    world_text: bool,
    pub(super) pages: Pages,
    end: Option<[u32; 2]>,
    /// By number, from 1, in the vertices of the layers.
    kinds: Vec<Kind>,
    vertices: Vec<vertices::Vertex>,
    draws: Vec<(Kind, Range<usize>)>,
    /// Layer and draws: of the shapes, then of the text.
    by_layer: [Vec<(usize, Range<usize>)>; 2],
    /// In their order, each with the number of our own ranges drawn before.
    steps: Vec<(usize, Step)>,
    /// First rank of each of `draws` in the list of the packs, then the end of the list.
    ranks: Vec<usize>,
    pub(super) asides: Asides,
}

/// Where the draws of the interface are recorded, whatever their family: they have one order.
const LIST: (Family, Layer) = (Family::Interface, Layer::Front);

/// Pipeline of the game for a shape under a blend of ours.
fn pipeline(blend: Blend, image: bool) -> &'static str {
    match (blend, image) {
        (Blend::Invert, false) => "gui_invert",
        (Blend::Additive, false) => "gui_text_highlight",
        (_, false) => "gui_default",
        (Blend::Invert, true) => "gui_crosshair",
        (Blend::Vignette, true) => "gui_vignette",
        (Blend::Additive, true) => "gui_nausea_overlay",
        (Blend::AdditiveAlpha, true) => "gui_mojang_logo",
        (Blend::Opaque, true) => "gui_opaque_textured_background",
        (Blend::Normal | Blend::Premultiplied, true) => "gui_textured",
    }
}

const WHITE: [f32; 4] = [1.0; 4];
/// How the game reads the images that it has drawn itself.
const REPEATED: Sampling =
    Sampling { repeat: true, smooth_when_small: false, smooth_when_large: false, mipmaps: false, anisotropy: 0 };
/// Corners of a whole image, in the order of the game.
const WHOLE: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];

/// Colour whose channels the game computes, then rounds down.
fn rounded_down(color: [f32; 4]) -> [f32; 4] {
    color.map(|c| (c.clamp(0.0, 1.0) * 255.0).floor() / 255.0)
}

impl Gui {
    /// From now on, the shapes, the text, the sky of the End and the texts of the world go to the shaders of the packs or
    /// not, with these images.
    pub fn give_to_packs(
        &mut self,
        queue: &wgpu::Queue,
        alone: &[(String, Image, Sampling)],
        atlases: Option<&Atlases>,
        [shapes, text, portals, world_text]: [bool; 4],
    ) {
        self.sheets_stamp += 1;
        self.packs = (shapes || text || portals || world_text).then(|| {
            let images = ScreenImages::new((&self.device, queue), alone, atlases, &self.atlas.sprites);
            let rank = |name| {
                let sprite = self.atlas.sprites.get(name)?;
                images.sprites.get(&(sprite.x, sprite.y)).copied()
            };
            let end = portals.then(|| Some([rank(END_IMAGES[0])?, rank(END_IMAGES[1])?])).flatten();
            Box::new(GameFaces {
                images,
                shapes,
                text,
                world_text,
                pages: Pages::default(),
                end,
                kinds: Vec::new(),
                vertices: Vec::new(),
                draws: Vec::new(),
                by_layer: Default::default(),
                steps: Vec::new(),
                ranks: Vec::new(),
                asides: Asides::default(),
            })
        });
    }

    /// The atlases of the packs were made again: their sprites are read in the new ones.
    pub fn follow_atlases(&mut self, atlases: &Atlases) {
        if let Some(packs) = &mut self.packs {
            packs.images.follow(atlases);
            self.sheets_stamp += 1;
        }
    }

    /// The shapes are recorded for the shaders of the packs.
    pub fn records_game_faces(&self) -> bool {
        self.packs.as_ref().is_some_and(|packs| packs.shapes)
    }

    /// A layer holds faces of the game or shapes of ours, never both: what comes next is of this sort.
    pub(super) fn keep_apart(&mut self, of_the_game: bool) {
        let other = |vertex: &Vertex| (vertex.mode[1] > 0) != of_the_game;
        if self.packs.is_some() && self.layers.last().is_some_and(|layer| layer.1.last().is_some_and(other)) {
            self.next_layer();
        }
    }

    fn game_face(&mut self, name: &'static str, reads: Reads, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], c: [[f32; 4]; 4]) {
        self.keep_apart(true);
        let face = self.numbered((name, reads), p, 0.0, uv, c);
        self.layers.last_mut().expect("layer").1.extend(face.into_iter().flatten());
    }

    /// Something of a text of the screens, over the shapes of its layer.
    pub(super) fn game_glyph(&mut self, sheet: Sheet, p: [[f32; 2]; 4], depth: f32, uv: [[f32; 2]; 4], c: [f32; 4]) {
        let grey = matches!(sheet, Sheet::Page { grey: true, .. });
        let name = if grey { "text_gui_grayscale" } else { "text_gui" };
        let face = self.numbered((name, Reads::Text(sheet)), p, depth, uv, [c; 4]);
        self.layers.last_mut().expect("layer").2.extend(face.into_iter().flatten());
    }

    /// Corners of a face with the number of its kind.
    fn numbered(
        &mut self,
        (pipeline, reads): (&'static str, Reads),
        p: [[f32; 2]; 4],
        depth: f32,
        uv: [[f32; 2]; 4],
        c: [[f32; 4]; 4],
    ) -> Option<[Vertex; 4]> {
        let (k, scissor) = (self.pose, self.scissor());
        let packs = self.packs.as_mut()?;
        let kind = Kind { pipeline, reads, scissor };
        if packs.kinds.last() != Some(&kind) {
            packs.kinds.push(kind);
        }
        let mode = [depth.to_bits(), packs.kinds.len() as u32];
        Some(std::array::from_fn(|i| Vertex { pos: p[i].map(|v| v * k), uv: uv[i], color: c[i], mode }))
    }

    /// What can be seen, in whole units; `None`: everything.
    fn scissor(&self) -> Option<[i32; 4]> {
        let k = self.pose;
        self.clip.map(|[x0, y0, x1, y1]| {
            let whole = |v: f32| (v * k).floor() as i32;
            let (left, top) = (whole(x0), whole(y0));
            [left, top, left + whole(x1 - x0), top + whole(y1 - y0)]
        })
    }

    /// Lays out a text of the screens. The game does not record a text that its scissor hides whole; it does not look at
    /// each glyph.
    pub(super) fn text_among_faces(&mut self, lay_out: impl FnOnce(&mut Gui) -> f32) -> f32 {
        let first = self.layers.last().map_or(0, |layer| layer.2.len());
        let end = lay_out(self);
        let screen = [0, 0, self.width as i32, self.height as i32];
        if let (Some(scissor), Some((_, _, text))) = (self.scissor(), self.layers.last_mut())
            && text.len() > first
            && is_empty(both(both(scissor, screen), bounds(&text[first..])))
        {
            text.truncate(first);
        }
        end
    }

    fn blend(&self) -> Blend {
        self.layers.last().map_or(Blend::Normal, |layer| layer.0)
    }

    /// Filled rectangle. The game starts from the corner at the bottom right.
    pub(super) fn game_fill(&mut self, [x0, y0, x1, y1]: [f32; 4], color: u32) {
        let (left, right, top, bottom) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
        let p = [[right, bottom], [right, top], [left, top], [left, bottom]];
        self.game_face(pipeline(self.blend(), false), Reads::Nothing, p, [[0.0; 2]; 4], [argb(color); 4]);
    }

    /// Rectangle from one colour at the top to another at the bottom.
    pub(super) fn game_gradient(&mut self, [x0, y0, x1, y1]: [f32; 4], top: u32, bottom: u32) {
        let (t, b) = (argb(top), argb(bottom));
        let p = Self::rect_quad(x0, y0, x1, y1);
        self.game_face(pipeline(self.blend(), false), Reads::Nothing, p, [[0.0; 2]; 4], [t, b, b, t]);
    }

    /// Part `f` (fractions: left, top, right, bottom) of the image of this rank.
    fn game_image(&mut self, rank: u32, r: [f32; 4], f: [f32; 4], color: [f32; 4]) {
        let Some(packs) = &self.packs else { return };
        if r[0] == r[2] || r[1] == r[3] {
            return;
        }
        let [left, top, right, bottom] = packs.images.list[rank as usize].place;
        let (u, v) = (|f: f32| left + (right - left) * f, |f: f32| top + (bottom - top) * f);
        let uv = [[u(f[0]), v(f[1])], [u(f[0]), v(f[3])], [u(f[2]), v(f[3])], [u(f[2]), v(f[1])]];
        let p = Self::rect_quad(r[0], r[1], r[2], r[3]);
        self.game_face(pipeline(self.blend(), true), Reads::Image(rank), p, uv, [color; 4]);
    }

    /// [`Gui::game_image`] for a sprite of ours.
    pub(super) fn game_part(&mut self, s: &Sprite, r: [f32; 4], f: [f32; 4], color: [f32; 4]) {
        let rank = self.packs.as_ref().and_then(|packs| packs.images.sprites.get(&(s.x, s.y)).copied());
        if let Some(rank) = rank {
            self.game_image(rank, r, f, color);
        }
    }

    /// A whole texture that is not a sprite of ours.
    fn game_texture(&mut self, id: &str, r: [f32; 4], color: [f32; 4]) {
        let rank = self.packs.as_ref().and_then(|packs| packs.images.others.get(id).copied());
        if let Some(rank) = rank {
            self.game_image(rank, r, [0.0, 0.0, 1.0, 1.0], color);
        }
    }

    /// Sprite at a size, according to its scaling.
    pub(super) fn game_sprite(&mut self, s: &Sprite, [x, y, w, h]: [f32; 4], color: [f32; 4]) {
        let (sw, sh, [left, top, right, bottom], stretched) = match s.scaling {
            Scaling::Stretch => return self.game_part(s, [x, y, x + w, y + h], [0.0, 0.0, 1.0, 1.0], color),
            Scaling::Tile { width, height } => {
                let size = [width as f32, height as f32];
                return self.game_tiles(s, [x, y, w, h], [0.0, 0.0, size[0], size[1]], size, color);
            }
            Scaling::NineSlice { width, height, border, stretch_inner } => {
                (width as f32, height as f32, border.map(|b| b as f32), stretch_inner)
            }
        };
        // Whole units: a border never goes past the middle.
        let half = |size: f32| (size as i32 / 2) as f32;
        let (left, right) = (left.min(half(w)), right.min(half(w)));
        let (top, bottom) = (top.min(half(h)), bottom.min(half(h)));
        // Place and size on the screen, then in the sprite: the first edge, the inside, the last edge, the whole.
        let along = |size: f32, of: f32, first: f32, last: f32| {
            let inside = (size - last - first, of - last - first);
            [
                [0.0, first, 0.0, first],
                [first, inside.0, first, inside.1],
                [size - last, last, of - last, last],
                [0.0, size, 0.0, of],
            ]
        };
        let (columns, rows) = (along(w, sw, left, right), along(h, sh, top, bottom));
        let parts: &[(usize, usize)] = match (w == sw, h == sh) {
            (true, true) => &[(3, 3)],
            (false, true) => &[(0, 3), (1, 3), (2, 3)],
            (true, false) => &[(3, 0), (3, 1), (3, 2)],
            (false, false) => &[(0, 0), (1, 0), (2, 0), (0, 2), (1, 2), (2, 2), (0, 1), (1, 1), (2, 1)],
        };
        for &(i, j) in parts {
            let ([dx, width, u, across], [dy, height, v, down]) = (columns[i], rows[j]);
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            let (x, y) = (x + dx, y + dy);
            if (i == 1 || j == 1) && !stretched {
                self.game_tiles(s, [x, y, width, height], [u, v, across, down], [sw, sh], color);
            } else {
                let part = [u / sw, v / sh, (u + across) / sw, (v + down) / sh];
                self.game_part(s, [x, y, x + width, y + height], part, color);
            }
        }
    }

    /// The part `tile` (place and size) of a sprite of size `of`, repeated: column after column, the last one cut.
    fn game_tiles(&mut self, s: &Sprite, r: [f32; 4], tile: [f32; 4], of: [f32; 2], color: [f32; 4]) {
        let ([x, y, w, h], [u, v, across, down]) = (r, tile);
        // The game stops on a tile without a size.
        if across <= 0.0 || down <= 0.0 {
            return;
        }
        let mut dx = 0.0;
        while dx < w {
            let width = across.min(w - dx);
            let mut dy = 0.0;
            while dy < h {
                let height = down.min(h - dy);
                let part = [u / of[0], v / of[1], (u + width) / of[0], (v + height) / of[1]];
                self.game_part(s, [x + dx, y + dy, x + dx + width, y + dy + height], part, color);
                dy += down;
            }
            dx += across;
        }
    }

    /// Icon of an item: first row at the bottom of its image, like all that the game draws itself.
    pub(super) fn game_item(&mut self, p: [[f32; 2]; 4], [u0, v0, u1, v1]: [f32; 4]) {
        let (top, bottom) = (1.0 - v0, 1.0 - v1);
        let uv = [[u0, top], [u0, bottom], [u1, bottom], [u1, top]];
        self.game_face("gui_textured_premultiplied_alpha", Reads::Items, p, uv, [WHITE; 4]);
    }

    /// Image of something drawn aside, first row at the bottom too.
    pub(super) fn game_aside(&mut self, kind: Aside, [x0, y0, x1, y1]: [f32; 4]) {
        let (p, uv) = (Self::rect_quad(x0, y0, x1, y1), [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]);
        self.game_face("gui_textured_premultiplied_alpha", Reads::Aside(kind), p, uv, [WHITE; 4]);
    }

    /// `false`: the portals of the End are not the packs'.
    pub(super) fn game_end_portal(&mut self, [x0, y0, x1, y1]: [f32; 4]) -> bool {
        let of_packs = self.packs.as_ref().is_some_and(|packs| packs.end.is_some());
        if of_packs {
            let p = [[x1, y1], [x1, y0], [x0, y0], [x0, y1]];
            self.game_face("end_portal_gui", Reads::End, p, WHOLE, [WHITE; 4]);
        }
        of_packs
    }

    /// Darkening of the edges of the view.
    pub(super) fn game_vignette(&mut self, [r, g, b]: [f32; 3]) {
        let whole = [0.0, 0.0, self.width, self.height];
        self.game_texture("minecraft:misc/vignette", whole, rounded_down([r, g, b, 1.0]));
    }

    /// What the camera shows over the world, at its place in the frame, not at all without one (a screen shown alone). To be
    /// called once the frame is complete, `ticks` advances of the textures after their start.
    pub fn game_overlays(&mut self, queue: &wgpu::Queue, ticks: u32, overlays: &[GuiOverlay<'_>]) {
        if overlays.is_empty() || self.overlay_layer.is_none() {
            return;
        }
        if overlays.iter().any(|overlay| matches!(overlay, GuiOverlay::Portal(_))) {
            self.animate_portal(queue, ticks);
        }
        (self.clip, self.pose) = (None, 1.0);
        self.draw_before(self.overlay_layer, |gui| {
            gui.stratum(Blend::Normal);
            overlays.iter().for_each(|overlay| gui.game_overlay(overlay));
        });
    }

    fn game_overlay(&mut self, overlay: &GuiOverlay<'_>) {
        let (w, h) = (self.width, self.height);
        let whole = [0.0, 0.0, w, h];
        let white = |alpha: f32| rounded_down([1.0, 1.0, 1.0, alpha]);
        match *overlay {
            GuiOverlay::Texture(id, alpha) => {
                let id = if id.contains(':') { id.into() } else { std::borrow::Cow::Owned(crate::overlays::norm(id)) };
                self.game_texture(&id, whole, white(alpha));
            }
            GuiOverlay::Portal(alpha) => {
                if let Some(s) = self.atlas.sprites.get(NETHER_PORTAL).copied() {
                    self.game_part(&s, whole, [0.0, 0.0, 1.0, 1.0], white(alpha));
                }
            }
            GuiOverlay::Nausea(strength) => {
                let r = crate::overlays::nausea_rect(strength, (w, h));
                self.stratum(Blend::Additive);
                let color = rounded_down([0.2 * strength, 0.4 * strength, 0.2 * strength, 1.0]);
                self.game_texture("minecraft:misc/nausea", r, color);
                self.stratum(Blend::Normal);
            }
            GuiOverlay::Scope(scale) => {
                let (scope, bands) = crate::overlays::scope_rects(scale, (w, h));
                self.game_texture("minecraft:misc/spyglass_scope", scope, WHITE);
                bands.into_iter().for_each(|r| self.game_fill(r, 0xff00_0000));
            }
        }
    }

    /// Veil over the panorama, under everything else.
    pub fn game_panorama_veil(&mut self) {
        if !self.records_game_faces() {
            return;
        }
        (self.clip, self.pose) = (None, 1.0);
        let whole = [0.0, 0.0, self.width, self.height];
        self.draw_before(Some(0), |gui| {
            gui.game_texture("minecraft:gui/title/background/panorama_overlay", whole, WHITE);
        });
    }

    /// Takes the faces of the game out of the layers: what is left there is ours to draw.
    pub(super) fn gather_faces(&mut self) {
        let Some(packs) = &mut self.packs else { return };
        packs.vertices.clear();
        packs.draws.clear();
        packs.by_layer.iter_mut().for_each(Vec::clear);
        packs.steps.clear();
        let screen = [0, 0, self.width as i32, self.height as i32];
        for (rank, (_, shapes, text)) in self.layers.iter_mut().enumerate() {
            for (of_text, faces) in [shapes, text].into_iter().enumerate() {
                // Our own text has numbers of its own.
                let ours = faces.first().is_none_or(|vertex| vertex.mode[1] == 0);
                if ours || of_text == 1 && !packs.text {
                    continue;
                }
                let first = packs.draws.len();
                for face in faces.as_chunks::<4>().0 {
                    let [depth, number] = face[0].mode;
                    let mut kind = packs.kinds[number as usize - 1];
                    kind.scissor = kind.scissor.map(|r| both(r, screen));
                    // The game does not record what its scissor hides.
                    if of_text == 0 && kind.scissor.is_some_and(|scissor| is_empty(both(scissor, bounds(face)))) {
                        continue;
                    }
                    let start = packs.vertices.len();
                    packs.vertices.extend(face.iter().map(|vertex| vertices::Vertex {
                        position: [vertex.pos[0], vertex.pos[1], f32::from_bits(depth)],
                        color: vertex.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8),
                        uv: vertex.uv,
                        ..Default::default()
                    }));
                    match packs.draws[first..].last_mut() {
                        Some((last, faces)) if *last == kind => faces.end = start + 4,
                        _ => packs.draws.push((kind, start..start + 4)),
                    }
                }
                faces.clear();
                packs.by_layer[of_text].push((rank, first..packs.draws.len()));
            }
        }
        packs.asides.append(&mut self.layers);
    }

    /// The faces of the frame go to the lists of the packs. After [`Gui::upload`].
    pub fn record_game_faces(&mut self, shaders: &mut PackShaders, values: &FrameValues) {
        let items = self.items.as_ref().and_then(crate::item_atlas::ItemAtlas::view);
        let Some(packs) = &mut self.packs else { return };
        packs.asides.record((&self.device, self.pipe_src.2), self.scale, shaders);
        shaders.draws.aim(None);
        let scale = self.scale as i32;
        let window = [values.size.0 as i32, values.size.1 as i32];
        shaders.draws.set(Block::Projection(projection(self.proj)));
        let model_view = Mat4::from_translation(Vec3::new(0.0, 0.0, -11000.0));
        shaders.draws.set(Block::Transforms(Transforms { model_view, ..Default::default() }));
        shaders.draws.set(Block::Fog(None));
        shaders.draws.set(Block::Lights(values.lights));
        packs.ranks.clear();
        for (kind, faces) in &packs.draws {
            packs.ranks.push(shaders.draws.len(LIST.0, LIST.1));
            let family = match kind.reads {
                Reads::End => Family::Portals,
                Reads::Text(_) => Family::InterfaceText,
                _ => Family::Interface,
            };
            // Improved transparency only changes how the world is drawn.
            let pipelines = shaders.families.get(&family);
            let image = |rank: u32| {
                let shown = &packs.images.list[rank as usize];
                Some((shown.view()?, shown.sampling))
            };
            let given = match kind.reads {
                Reads::Nothing => [None, None],
                Reads::Image(rank) => [image(rank), None],
                Reads::Items => [items.map(|view| (view, REPEATED)), None],
                Reads::Aside(kind) => [packs.asides.view(kind).map(|view| (view, REPEATED)), None],
                Reads::End => packs.end.map_or([None, None], |end| end.map(image)),
                Reads::Text(sheet) => [packs.sheet(sheet).map(|view| (view, Sampling::default())), None],
            };
            let named = ["Sampler0", "Sampler1"].into_iter().zip(given);
            let given =
                named.filter_map(|(name, image)| image.map(|(view, sampling)| Texture { name, view, sampling }));
            let given: Vec<Texture<'_>> = given.collect();
            let wanted = match kind.reads {
                Reads::Nothing => 0,
                Reads::Image(_) | Reads::Items | Reads::Aside(_) | Reads::Text(_) => 1,
                Reads::End => 2,
            };
            let Some(pipeline) = pipelines.and_then(|pipelines| pipelines.get(kind.pipeline)).cloned() else {
                continue;
            };
            // A place of ours where nothing was written yet: there is nothing to see.
            if given.len() < wanted {
                continue;
            }
            let scissor = kind.scissor.map(|[left, top, right, bottom]| {
                let (left, top) = (left * scale, top * scale);
                let (right, bottom) = ((right * scale).min(window[0]), (bottom * scale).min(window[1]));
                [left, top, right - left, bottom - top].map(|v| v.max(0) as u32)
            });
            let vertices = Vertices::Interface(&packs.vertices[faces.clone()]);
            shaders.draws.push(LIST, &pipeline, &given, scissor, vertices);
        }
        packs.ranks.push(shaders.draws.len(LIST.0, LIST.1));
    }

    /// [`Gui::draw_blur_part_models`], each face that went to `draws`, the lists of the packs, in its place. Models that are
    /// one of these faces are drawn before ([`Gui::encode_asides`]), and not asked for here.
    pub fn draw_among_faces(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        after: bool,
        draws: Option<&Draws>,
        between: impl FnOnce(&mut wgpu::RenderPass<'_>),
        models: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) {
        let (Some(packs), Some(draws)) = (&self.packs, draws) else {
            return self.draw_blur_part_models(pass, after, between, models);
        };
        let (mut between, mut models) = (Some(between), Some(models));
        let (mut next, mut blurred, mut bound) = (0, false, false);
        let steps = packs.steps.iter().map(|(before, step)| (*before, Some(step)));
        for (before, step) in steps.chain([(packs.asides.before(self.ranges.len()), None)]) {
            let ours = &self.ranges[std::mem::replace(&mut next, before)..before];
            if blurred == after {
                for (blend, range) in ours {
                    if let Some((buffer, _)) = self.vb.as_ref().filter(|_| !bound) {
                        self.bind_frame(pass, buffer);
                        bound = true;
                    }
                    self.draw_range(pass, *blend, range.clone());
                }
            }
            match step {
                Some(Step::Blur) => blurred = true,
                _ if blurred != after => {}
                Some(Step::Faces(faces)) => {
                    let ranks = packs.ranks[faces.start]..packs.ranks[faces.end];
                    draws.replay_some(LIST.0, LIST.1, ranks, pass);
                    bound = false;
                }
                Some(Step::Overlays) => {
                    if let Some(between) = between.take() {
                        between(pass);
                        bound = false;
                    }
                }
                Some(Step::Models) => {
                    if let Some(models) = models.take().filter(|_| !packs.asides.shows(Aside::Models)) {
                        self.cut_models(pass, models);
                        bound = false;
                    }
                }
                None => {}
            }
        }
    }
}

impl GameFaces {
    /// Forgets the frame before.
    pub(super) fn begin(&mut self) {
        self.kinds.clear();
        self.asides.begin();
    }

    /// New texels of the sprite of ours at this place.
    pub(super) fn write(&self, queue: &wgpu::Queue, device: &wgpu::Device, s: &Sprite, rgba: &[u8]) {
        if (self.shapes || self.text || self.world_text)
            && let Some(rank) = self.images.sprites.get(&(s.x, s.y))
        {
            self.images.list[*rank as usize].write(device, queue, (s.width, s.height), rgba);
        }
    }

    /// Notes the text of layer `rank`, which comes after `ranges` ranges of ours; `true`: there is some.
    pub(super) fn reach_text(&mut self, rank: usize, ranges: usize) -> bool {
        let text = self.by_layer[1].binary_search_by_key(&rank, |(layer, _)| *layer);
        self.steps.extend(text.map(|i| (ranges, Step::Faces(self.by_layer[1][i].1.clone()))));
        text.is_ok()
    }

    /// Notes what comes before the text of layer `rank`, after `ranges` ranges of ours; `true`: something does.
    /// `marks`: layers before which the blur, the overlays and the models are.
    pub(super) fn reach(&mut self, rank: usize, ranges: usize, marks: [Option<usize>; 3]) -> bool {
        let before = self.steps.len();
        for (mark, step) in marks.into_iter().zip([Step::Blur, Step::Overlays, Step::Models]) {
            if mark == Some(rank) {
                self.steps.push((ranges, step));
            }
        }
        if let Ok(i) = self.by_layer[0].binary_search_by_key(&rank, |(layer, _)| *layer) {
            self.steps.push((ranges, Step::Faces(self.by_layer[0][i].1.clone())));
        }
        self.asides.reach(rank, ranges) || self.steps.len() > before
    }
}

/// Pipeline, scissor and vertices of a draw.
#[cfg(test)]
pub(crate) type Recorded = (&'static str, Option<[i32; 4]>, Vec<vertices::Vertex>);

#[cfg(test)]
impl Gui {
    /// What the frame sent so far gives to the shaders of the packs.
    pub(crate) fn recorded_faces(&self) -> Vec<Recorded> {
        let Some(packs) = &self.packs else { return Vec::new() };
        let one = |(kind, faces): &(Kind, Range<usize>)| {
            (kind.pipeline, kind.scissor, packs.vertices[faces.clone()].to_vec())
        };
        packs.draws.iter().map(one).collect()
    }

    /// Where a sprite is in the image that the game reads it from.
    pub(crate) fn place_of(&self, name: &str) -> [f32; 4] {
        let (packs, s) = (self.packs.as_ref().expect("packs"), &self.atlas.sprites[name]);
        packs.images.list[packs.images.sprites[&(s.x, s.y)] as usize].place
    }
}

/// The game counts the rows from the top, and lays everything at the far end of a depth that nothing reads.
fn projection([w, h]: [f32; 2]) -> Mat4 {
    Mat4::from_cols_array(&[
        2.0 / w,
        0.0,
        0.0,
        0.0,
        0.0,
        -2.0 / h,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0 / 10000.0,
        0.0,
        -1.0,
        1.0,
        1.1,
        1.0,
    ])
}

fn both(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

fn is_empty([left, top, right, bottom]: [i32; 4]) -> bool {
    left >= right || top >= bottom
}

/// Whole units around some faces, whatever way they are turned.
fn bounds(faces: &[Vertex]) -> [i32; 4] {
    let along = |axis: usize| {
        let (low, high) = faces.iter().fold((f32::MAX, f32::MIN), |(low, high), vertex| {
            let v = vertex.pos[axis];
            (low.min(v), high.max(v))
        });
        let first = low.floor() as i32;
        (first, first + (high - low).ceil() as i32)
    };
    let ((left, right), (top, bottom)) = (along(0), along(1));
    [left, top, right, bottom]
}
