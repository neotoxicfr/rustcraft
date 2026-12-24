//! The texts for the shaders of the packs: the same layout as ours (`Gui::text_layout`), whose faces go here instead of
//! our quads, with the depths, the corners and the pages of glyphs of the game. Those of the screens join the shapes
//! (`game_faces.rs`); those of the world are laid out one by one and kept by whoever shows them.

use hashbrown::HashMap;
use rc_assets::font::{Bitmap, Glyph};
use rc_text::StyledChar;

use super::game_faces::GameFaces;
use super::{Gui, PAGE, Slot, Sprite, slot_uv};
use crate::pack_shaders::entities::View;
use crate::pack_shaders::pipelines::PackShaders;
use crate::pack_shaders::text::{Face, Sheet, Texts};

/// Depth of what stands over its shadow, in units of the text.
pub(super) const OVER_SHADOW: f32 = 0.03;
/// Between the two strokes of a bold glyph.
pub(super) const BOLD_STROKES: f32 = 0.001;
/// Of the lines under and through the text: kept even on the screen, where the rest is flat.
pub(super) const LINES: f32 = 0.01;
/// Of what is behind the text. Flat on the screen: the game keeps it there, which puts it past the end of the depth and
/// hides it, but then nothing of ours asks for one.
const BACKGROUND: f32 = -0.01;
/// Key of the white glyph, which fills the lines and the backgrounds.
pub(super) const WHITE_GLYPH: (usize, u32) = (usize::MAX - 1, 0);

/// Pages of glyphs like those of the game: a font has its own, and what has colours is apart from what is only covered.
#[derive(Default)]
pub(super) struct Pages {
    list: Vec<Page>,
    /// By key ([`Gui::glyph_key`]); `None`: too large for a page.
    slots: HashMap<(usize, u32), Option<Slot>>,
}

struct Page {
    font: usize,
    grey: bool,
    view: wgpu::TextureView,
    /// Where the next glyph goes, and height of its row.
    next: [u32; 3],
}

impl Page {
    fn new(device: &wgpu::Device, font: usize, grey: bool) -> Page {
        let format = if grey { wgpu::TextureFormat::R8Unorm } else { wgpu::TextureFormat::Rgba8Unorm };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyphs for the shaders of packs"),
            size: wgpu::Extent3d { width: PAGE, height: PAGE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Page { font, grey, view: texture.create_view(&Default::default()), next: [0; 3] }
    }

    /// Takes a place for a glyph, a texel away from the others.
    fn take(&mut self, [w, h]: [u32; 2]) -> Option<[u32; 2]> {
        let [x, y, row] = self.next;
        let [x, y, row] = if x + w > PAGE { [0, y + row + 1, 0] } else { [x, y, row] };
        if x + w > PAGE || y + h > PAGE {
            return None;
        }
        self.next = [x + w + 1, y, row.max(h)];
        Some([x, y])
    }
}

/// The glyph only says how much each pixel is covered: those of the TrueType fonts. The game reads the images of all the
/// others with colours.
fn is_grey(bitmap: &Bitmap) -> bool {
    matches!(bitmap, Bitmap::Gray { .. })
}

impl Pages {
    fn place(&mut self, (device, queue): (&wgpu::Device, &wgpu::Queue), font: usize, bitmap: &Bitmap) -> Option<Slot> {
        let (w, h) = bitmap.size();
        if w > PAGE || h > PAGE {
            return None;
        }
        let grey = is_grey(bitmap);
        let mut free = self.list.iter_mut().enumerate().filter(|(_, page)| (page.font, page.grey) == (font, grey));
        let (rank, [x, y]) = free.find_map(|(rank, page)| Some((rank, page.take([w, h])?))).or_else(|| {
            let mut page = Page::new(device, font, grey);
            let place = page.take([w, h])?;
            self.list.push(page);
            Some((self.list.len() - 1, place))
        })?;
        let mut texels = bitmap.rgba();
        if grey {
            texels = texels.into_iter().step_by(4).collect();
        }
        let row = texels.len() as u32 / h.max(1);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.list[rank].view.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        Some(Slot { page: rank as u32, x, y, w, h })
    }
}

impl GameFaces {
    /// What a sheet is on the card; `None`: nothing was written there.
    pub(super) fn sheet(&self, sheet: Sheet) -> Option<&wgpu::TextureView> {
        match sheet {
            Sheet::Page { rank, .. } => self.pages.list.get(rank as usize).map(|page| &page.view),
            Sheet::Image(rank) => self.images.list[rank as usize].view(),
        }
    }
}

impl Gui {
    /// The text laid out now goes to the shaders of the packs.
    pub(super) fn text_to_packs(&self) -> bool {
        self.faces.is_some() || self.packs.as_ref().is_some_and(|packs| packs.text)
    }

    /// Changes when the faces laid out before no longer hold: other fonts or other images.
    pub fn sheets_stamp(&self) -> u32 {
        self.sheets_stamp
    }

    /// Place of a glyph in the pages of the packs, made on first use.
    pub(super) fn page_slot(&mut self, queue: &wgpu::Queue, key: (usize, u32), g: &Glyph) -> Option<Slot> {
        // The default font has the white glyph.
        let font = if key == WHITE_GLYPH { self.glyph_key(self.default_font, 0, false).0 } else { key.0 };
        let pages = &mut self.packs.as_mut()?.pages;
        if let Some(slot) = pages.slots.get(&key) {
            return *slot;
        }
        let slot = pages.place((&self.device, queue), font, g.bitmap.as_ref()?);
        pages.slots.insert(key, slot);
        slot
    }

    /// Known place of a glyph, in our pages or in those of the packs.
    pub(super) fn known_slot(&self, key: (usize, u32)) -> Option<Slot> {
        if self.text_to_packs() {
            return *self.packs.as_ref()?.pages.slots.get(&key)?;
        }
        self.slots.get(&key).copied()
    }

    /// Head of slot `sprite`, for the shaders of the packs: in its places in a skin, where the game reads it.
    pub(super) fn write_head(&self, queue: &wgpu::Queue, sprite: &Sprite, face: &[u8], hat: &[u8]) {
        const SIDE: usize = 64;
        let Some(packs) = &self.packs else { return };
        let mut skin = vec![0; SIDE * SIDE * 4];
        for (left, texels) in [(8, face), (40, hat)] {
            for (y, row) in texels.as_chunks::<{ 8 * 4 }>().0.iter().enumerate() {
                skin[((8 + y) * SIDE + left) * 4..][..row.len()].copy_from_slice(row);
            }
        }
        let size = (SIDE as u32, SIDE as u32);
        packs.write(queue, &self.device, &Sprite { width: size.0, height: size.1, ..*sprite }, &skin);
    }

    /// Other fonts: other pages.
    pub(super) fn forget_pages(&mut self) {
        self.sheets_stamp += 1;
        if let Some(packs) = &mut self.packs {
            packs.pages = Pages::default();
        }
    }

    fn text_face(&mut self, sheet: Sheet, corners: [[f32; 2]; 4], depth: f32, uv: [[f32; 2]; 4], color: [f32; 4]) {
        let Some(faces) = &mut self.faces else { return self.game_glyph(sheet, corners, depth, uv, color) };
        let color = color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        faces.push(Face { sheet, corners, depth, uv, color });
    }

    fn sheet_of(&self, s: Slot) -> Sheet {
        let grey = self.packs.as_ref().is_some_and(|packs| packs.pages.list[s.page as usize].grey);
        Sheet::Page { rank: s.page, grey }
    }

    /// Everything but the lines is flat on the screen.
    fn depth_of(&self, depth: f32) -> f32 {
        if self.faces.is_some() { depth } else { 0.0 }
    }

    /// A glyph whose corners are known, in the order of the game.
    pub(super) fn glyph_face(&mut self, s: Slot, corners: [[f32; 2]; 4], depth: f32, color: [f32; 4]) {
        self.text_face(self.sheet_of(s), corners, self.depth_of(depth), slot_uv(s), color);
    }

    /// Fills what is behind a text.
    pub(super) fn background(&mut self, queue: &wgpu::Queue, rect: [f32; 4], color: [f32; 4]) {
        let (white, depth) = (self.white.clone(), self.depth_of(BACKGROUND));
        self.effect(queue, &white, rect, depth, color);
    }

    /// A line or a background: the game starts from the corner at the bottom left.
    pub(super) fn line_face(&mut self, s: Slot, [x0, y0, x1, y1]: [f32; 4], depth: f32, color: [f32; 4]) {
        self.text_face(self.sheet_of(s), [[x0, y1], [x1, y1], [x1, y0], [x0, y0]], depth, slot_uv(s), color);
    }

    /// An object in a text. `hat`: of a head, whether it has one; its image then is the whole skin.
    pub(super) fn object_face(&mut self, s: &Sprite, hat: Option<bool>, r: [f32; 4], depth: f32, color: [f32; 4]) {
        let Some(packs) = &self.packs else { return };
        let Some(rank) = packs.images.sprites.get(&(s.x, s.y)).copied() else { return };
        let place = packs.images.list[rank as usize].place;
        // The game looks for the head in a skin of 64 by 64.
        let of_skin = |x: f32| [x / 64.0, 8.0 / 64.0, (x + 8.0) / 64.0, 16.0 / 64.0];
        let (first, second) = match hat {
            Some(hat) => (of_skin(8.0), hat.then(|| of_skin(40.0))),
            None => (place, None),
        };
        let depth = self.depth_of(depth);
        for [u0, v0, u1, v1] in [Some(first), second].into_iter().flatten() {
            let uv = [[u0, v0], [u0, v1], [u1, v1], [u1, v0]];
            self.text_face(Sheet::Image(rank), Self::rect_quad(r[0], r[1], r[2], r[3]), depth, uv, color);
        }
    }

    /// The faces of a line that starts at `at`, for the shaders of the packs, and where it ends. `copy`: how far it is from
    /// the text whose outline it draws, in offsets of the shadow of each glyph.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text_faces(
        &mut self,
        queue: &wgpu::Queue,
        chars: &[StyledChar],
        at: [f32; 2],
        color: u32,
        shadow: bool,
        background: u32,
        copy: [f32; 2],
    ) -> (Vec<Face>, f32) {
        let order = self.visual_order(chars);
        let (faces, copy) = (self.faces.replace(Vec::new()), std::mem::replace(&mut self.copy, copy));
        let end = self.text_layout(queue, chars, order.as_deref(), at, color, shadow, background);
        self.copy = copy;
        (std::mem::replace(&mut self.faces, faces).unwrap_or_default(), end)
    }

    /// The same, centred on 0 by its width in whole units.
    pub(crate) fn centred_faces(
        &mut self,
        queue: &wgpu::Queue,
        chars: &[StyledChar],
        color: u32,
        background: u32,
    ) -> Vec<Face> {
        let (mut faces, width) = self.text_faces(queue, chars, [0.0; 2], color, false, background, [0.0; 2]);
        let left = width.ceil() / 2.0;
        faces.iter_mut().flat_map(|face| &mut face.corners).for_each(|corner| corner[0] -= left);
        faces
    }

    /// A background alone.
    pub(crate) fn background_face(&mut self, queue: &wgpu::Queue, rect: [f32; 4], color: u32) -> Option<Face> {
        let faces = self.faces.replace(Vec::new());
        self.background(queue, rect, super::argb(color));
        std::mem::replace(&mut self.faces, faces)?.pop()
    }

    /// Starts a frame whose texts of the world go to the shaders of the packs or not.
    pub fn begin_world_texts(&mut self, to_the_packs: bool) {
        if to_the_packs != self.texts.is_some() {
            self.texts = to_the_packs.then(Default::default);
        }
        if let Some(texts) = &mut self.texts {
            texts.clear();
        }
    }

    /// Where to add them; `None`: our own draw them.
    pub(crate) fn world_texts(&mut self) -> Option<&mut Texts> {
        self.texts.as_deref_mut()
    }

    /// Records those of the hand or all the others: see [`Texts::record`].
    pub fn record_world_texts(&self, packs: &mut PackShaders, hand: bool, view: &View<'_>, light: &wgpu::TextureView) {
        if let (Some(texts), Some(of_packs)) = (&self.texts, &self.packs) {
            texts.record(packs, hand, (view, light), |sheet| of_packs.sheet(sheet));
        }
    }

    /// Sizes of the pages, and whether they are grey.
    #[cfg(test)]
    pub(crate) fn pages_of_packs(&self) -> Vec<(u32, bool)> {
        let pages = self.packs.as_ref().map_or(&[][..], |packs| &packs.pages.list);
        pages.iter().map(|page| (page.view.texture().width(), page.grey)).collect()
    }
}
