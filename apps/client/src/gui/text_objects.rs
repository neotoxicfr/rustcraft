//! Objects drawn in text (`object` components, `text.md` § 5.2): sprite from any known
//! atlas of the game, or player head (8 × 8 face, hat on top as chosen).
//!
//! Sprites of the interface atlas are taken as they are; the others are read on first
//! request (atlas sources) and copied into a reserved slot `dyn/text_obj/<i>`, heads
//! into `dyn/text_head/<i>`; the least recently drawn gives up its place. An animated sprite
//! follows the clock of the block textures, its slot rewritten when its frame changes and only
//! while it is drawn. Sprite not found:
//! missing texture; unknown atlas: the missing glyph (advance of that glyph), like the game.

use std::sync::Arc;

use hashbrown::{HashMap, HashSet};
use rc_assets::font::{Bitmap, Glyph};
use rc_assets::gui::{KNOWN_ATLASES, MISSING_SPRITE, Sprite, TEXT_HEAD_SLOTS, TEXT_OBJECT_SIZE, TEXT_OBJECT_SLOTS};
use rc_assets::texture::Image;
use rc_text::ObjectFont;

use super::{Gui, Slot};
use crate::sprite_anim::{self, SpriteAnim};

/// Content of a head slot: skin identity, hat, skin generation.
type HeadKey = (u128, bool, u32);

pub struct TextObjects {
    /// Reserved slots of the interface atlas (objects, heads), in order.
    obj_sprites: Vec<Sprite>,
    head_sprites: Vec<Sprite>,
    /// Resources (reading of sprites and skins on demand); set with the renderer.
    pub assets: Option<Arc<rc_assets::Assets>>,
    /// Atlas object font → slot of the interface atlas already resolved.
    resolved: HashMap<String, Resolved>,
    /// Slots `dyn/text_obj/<i>`: object font copied, last frame drawn.
    obj_slots: Vec<(Option<String>, u64)>,
    /// Animation of the sprite of each slot (`None`: still).
    obj_anims: [Option<SpriteAnim>; TEXT_OBJECT_SLOTS],
    head_slots: Vec<(Option<HeadKey>, u64)>,
    /// Skins received for the requested heads: face, hat, generation.
    skins: HashMap<u128, (Vec<u8>, Vec<u8>, u32)>,
    asked: HashSet<u128>,
    /// Skins to request (identity, profile), emptied by the main loop.
    pub wanted: Vec<(u128, String)>,
    pub(super) frame: u64,
    warned: bool,
    /// What the slots hold, by place in the interface atlas, and what the pages of glyphs hold of it: the texts of the
    /// world read nothing else.
    texels: HashMap<(u32, u32), Arc<Image>>,
    in_pages: HashMap<(u32, u32), Arc<Image>>,
}

#[derive(Clone, Copy)]
enum Resolved {
    Gui(Sprite),
    Slot(usize),
    Missing,
}

impl TextObjects {
    pub fn new(atlas: &rc_assets::gui::GuiAtlas) -> Self {
        let slots = |name: &str, n: usize| (0..n).filter_map(|i| atlas.sprites.get(&format!("{name}/{i}")).copied()).collect();
        TextObjects {
            obj_sprites: slots("dyn/text_obj", TEXT_OBJECT_SLOTS),
            head_sprites: slots("dyn/text_head", TEXT_HEAD_SLOTS),
            assets: None,
            resolved: HashMap::new(),
            obj_slots: Vec::new(),
            obj_anims: [const { None }; TEXT_OBJECT_SLOTS],
            head_slots: Vec::new(),
            skins: HashMap::new(),
            asked: HashSet::new(),
            wanted: Vec::new(),
            frame: 0,
            warned: false,
            texels: HashMap::new(),
            in_pages: HashMap::new(),
        }
    }

    /// Skin arrived (Tab list, placed or item heads, text): face and hat kept even if
    /// the text has not requested it yet, because a key already requested elsewhere is not delivered
    /// a second time. Beyond `MAX_SKINS`, only the skins requested by the text get in.
    pub fn skin(&mut self, key: u128, img: &Image) {
        if !self.asked.contains(&key) && !self.skins.contains_key(&key) && self.skins.len() >= MAX_SKINS {
            return;
        }
        let Some((face, hat)) = crate::tablist::face_parts(img) else { return };
        let generation = self.skins.get(&key).map_or(0, |s| s.2) + 1;
        self.skins.insert(key, (face, hat, generation));
    }

    /// Content of a head slot; requests the profile's skin the first time.
    fn head_key(&mut self, hat: bool, uuid: u128, request: Option<(u128, &str)>, body: &str) -> HeadKey {
        if !body.is_empty() {
            (rc_text::head_hash(body), hat, u32::MAX)
        } else if let Some((key, spec)) = request {
            if self.asked.insert(key) {
                self.wanted.push((key, spec.to_owned()));
            }
            match self.skins.get(&key) {
                Some(s) => (key, hat, s.2),
                // Default skin until it arrives: chosen by the identifier, not by the request.
                None => (uuid, hat, 0),
            }
        } else {
            (uuid, hat, 0)
        }
    }

    /// Pixels of slot `slot` after `ticks` advances of the animations, when they are not the ones
    /// that it shows.
    fn next_pixels(&mut self, slot: usize, ticks: u32) -> Option<Vec<u8>> {
        let anim = self.obj_anims[slot].as_mut()?;
        anim.seek(ticks).then(|| anim.current(TEXT_OBJECT_SIZE).map(|i| i.rgba))?
    }

    /// More distinct objects in a frame than slots: reported once.
    fn saturated(&mut self) {
        if !self.warned {
            self.warned = true;
            eprintln!("text: more distinct objects in a frame than reserved slots");
        }
    }
}

/// Pixels of a sprite of an atlas after `ticks` advances of the animations, at the size of a slot,
/// and its animation.
fn atlas_pixels(assets: &rc_assets::Assets, atlas: &str, sprite: &str, ticks: u32) -> Option<(Vec<u8>, Option<SpriteAnim>)> {
    let (frames, animation) = rc_assets::gui::atlas_frames(assets, atlas, sprite)?;
    let size = |f: &Image| f.resized(TEXT_OBJECT_SIZE);
    let Some(animation) = animation else { return Some((size(frames.first()?).rgba, None)) };
    let mut anim = SpriteAnim::new(frames.iter().map(|f| vec![size(f)]).collect(), &animation)?;
    anim.seek(ticks);
    Some((anim.current(TEXT_OBJECT_SIZE)?.rgba, Some(anim)))
}

/// Skins kept without a text request (face + hat: 512 bytes each).
const MAX_SKINS: usize = 1024;

/// Free slot, otherwise the least recently drawn; never a slot already drawn in
/// frame `frame` (a quad emitted earlier would show the new content): `None`, everything is taken.
fn victim<K>(slots: &mut Vec<(Option<K>, u64)>, n: usize, frame: u64) -> Option<usize> {
    if slots.len() < n {
        slots.push((None, 0));
        return Some(slots.len() - 1);
    }
    (0..slots.len())
        .filter(|&i| slots[i].0.is_none() || slots[i].1 != frame)
        .min_by_key(|&i| (slots[i].0.is_some(), slots[i].1))
}

impl Gui {
    /// Sprite of the interface atlas that draws this object; `None`: atlas unknown to the game
    /// (the character is then drawn with the missing glyph).
    pub(super) fn object_sprite(&mut self, queue: &wgpu::Queue, font: &str, o: ObjectFont<'_>) -> Option<Sprite> {
        match o {
            ObjectFont::Atlas { atlas, sprite } => self.atlas_object(queue, font, atlas, sprite),
            ObjectFont::Player { hat, uuid, request, body } => self.head_object(queue, hat, uuid, request, body),
        }
    }

    fn atlas_object(&mut self, queue: &wgpu::Queue, font: &str, atlas: &str, sprite: &str) -> Option<Sprite> {
        if !KNOWN_ATLASES.contains(&atlas) {
            return None;
        }
        let frame = self.objects.frame;
        // The sprites of the interface have a slot of their own outside of it.
        let in_the_world = (self.outside && atlas == "minecraft:gui").then(|| format!("{font} "));
        let font = in_the_world.as_deref().unwrap_or(font);
        let known = match self.objects.resolved.get(font) {
            Some(Resolved::Slot(i)) if self.objects.obj_slots[*i].0.as_deref() == Some(font) => Some(Resolved::Slot(*i)),
            Some(Resolved::Slot(_)) | None => None,
            Some(r) => Some(*r),
        };
        let r = match known {
            Some(r) => r,
            None => {
                // All slots taken in this frame: missing texture (advance 8 like the
                // measure), nothing kept; retry on the next frame.
                let Some(r) = self.load_atlas_object(queue, font, atlas, sprite) else {
                    self.objects.saturated();
                    return self.atlas.sprites.get(MISSING_SPRITE).copied();
                };
                self.objects.resolved.insert(font.to_owned(), r);
                r
            }
        };
        match r {
            Resolved::Gui(s) => Some(s),
            Resolved::Slot(i) => {
                self.objects.obj_slots[i].1 = frame;
                if let Some(rgba) = self.objects.next_pixels(i, sprite_anim::ticks()) {
                    let n = TEXT_OBJECT_SIZE;
                    self.write_object(queue, &format!("dyn/text_obj/{i}"), n, rgba);
                }
                self.objects.obj_sprites.get(i).copied()
            }
            Resolved::Missing => self.atlas.sprites.get(MISSING_SPRITE).copied(),
        }
    }

    /// `None`: no slot can be freed in this frame (nothing is read).
    fn load_atlas_object(&mut self, queue: &wgpu::Queue, font: &str, atlas: &str, sprite: &str) -> Option<Resolved> {
        if atlas == "minecraft:gui"
            && !self.outside
            && let Some(&s) = self.atlas.sprites.get(sprite.strip_prefix("minecraft:").unwrap_or(sprite))
        {
            return Some(Resolved::Gui(s));
        }
        let o = &mut self.objects;
        let i = victim(&mut o.obj_slots, o.obj_sprites.len(), o.frame)?;
        let ticks = sprite_anim::ticks();
        let Some((rgba, anim)) = o.assets.as_deref().and_then(|a| atlas_pixels(a, atlas, sprite, ticks)) else {
            return Some(Resolved::Missing);
        };
        let n = TEXT_OBJECT_SIZE;
        if !self.write_object(queue, &format!("dyn/text_obj/{i}"), n, rgba) {
            return Some(Resolved::Missing);
        }
        self.objects.obj_anims[i] = anim;
        self.objects.obj_slots[i] = (Some(font.to_owned()), self.objects.frame);
        Some(Resolved::Slot(i))
    }

    /// Fills the slot `name` of the interface atlas, `side` pixels wide.
    fn write_object(&mut self, queue: &wgpu::Queue, name: &str, side: u32, rgba: Vec<u8>) -> bool {
        if !self.write_sprite(queue, name, (side, side), &rgba) {
            return false;
        }
        let slot = &self.atlas.sprites[name];
        self.objects.texels.insert((slot.x, slot.y), Arc::new(Image { width: side, height: side, rgba }));
        true
    }

    /// What the slot `s` shows, in the pages of glyphs.
    pub(super) fn object_slot(&mut self, queue: &wgpu::Queue, s: &Sprite) -> Option<Slot> {
        let at = (s.x, s.y);
        let missing = || Arc::new(Image::missing(TEXT_OBJECT_SIZE));
        let image = self.objects.texels.entry(at).or_insert_with(missing).clone();
        let (key, size) = ((usize::MAX - 2, at.0 << 16 | at.1), 8.0);
        let bitmap = Bitmap::Sheet { sheet: image.clone(), x: 0, y: 0, w: image.width, h: image.height };
        match self.objects.in_pages.insert(at, image.clone()) {
            Some(known) if Arc::ptr_eq(&known, &image) => self.slots.get(&key).copied(),
            Some(_) => {
                let slot = *self.slots.get(&key)?;
                self.send_glyph(queue, slot, &bitmap);
                Some(slot)
            }
            None => {
                let (left, top, right, bottom) = (0.0, 0.0, size, size);
                let bitmap = Some(bitmap);
                self.slot(queue, key, &Glyph { advance: size, offset: 1.0, left, top, right, bottom, bitmap })
            }
        }
    }

    fn head_object(
        &mut self,
        queue: &wgpu::Queue,
        hat: bool,
        uuid: Result<u128, &str>,
        request: Option<(u128, &str)>,
        body: &str,
    ) -> Option<Sprite> {
        let uuid = uuid.unwrap_or_else(rc_client::offline_uuid);
        let key = self.objects.head_key(hat, uuid, request, body);
        let o = &mut self.objects;
        let frame = o.frame;
        let slot = match o.head_slots.iter().position(|s| s.0 == Some(key)) {
            Some(i) => i,
            None => {
                let n = o.head_sprites.len();
                let Some(i) = victim(&mut o.head_slots, n, frame) else {
                    o.saturated();
                    return self.atlas.sprites.get(MISSING_SPRITE).copied();
                };
                // Unreadable skin (resources absent): missing texture, advance 8 like the
                // measure (the game always has a default skin).
                let Some((face, hat_layer)) = self.head_pixels(key, uuid, body) else {
                    return self.atlas.sprites.get(MISSING_SPRITE).copied();
                };
                let rgba = crate::tablist::compose(&face, &hat_layer, key.1, false);
                if !self.write_object(queue, &format!("dyn/text_head/{i}"), 8, rgba) {
                    return self.atlas.sprites.get(MISSING_SPRITE).copied();
                }
                self.write_head(queue, &self.objects.head_sprites[i], &face, &hat_layer);
                self.objects.head_slots[i].0 = Some(key);
                i
            }
        };
        self.objects.head_slots[slot].1 = frame;
        self.objects.head_sprites.get(slot).copied()
    }

    /// 8 × 8 pixels of the face and of the hat of a head: skin received, otherwise forced skin or default skin.
    fn head_pixels(&self, key: HeadKey, uuid: u128, body: &str) -> Option<(Vec<u8>, Vec<u8>)> {
        let o = &self.objects;
        Some(match o.skins.get(&key.0).filter(|_| key.2 != 0 && key.2 != u32::MAX) {
            Some(s) => (s.0.clone(), s.1.clone()),
            None => {
                let assets = o.assets.as_deref()?;
                let img = if body.is_empty() {
                    crate::tablist::default_skin(assets, uuid)
                } else {
                    let (ns, path) = body.split_once(':').unwrap_or(("minecraft", body));
                    assets.image(&format!("assets/{ns}/textures/{path}.png"))
                };
                crate::tablist::face_parts(&img?)?
            }
        })
    }
}

#[cfg(test)]
mod tests_ecarts_m33;
#[cfg(test)]
mod tests_ecarts_sh11;

#[cfg(test)]
mod tests {
    use super::*;

    fn objects() -> TextObjects {
        let image = Image { width: 1, height: 1, rgba: vec![0; 4] };
        TextObjects::new(&rc_assets::gui::GuiAtlas { image, sprites: HashMap::new() })
    }

    #[test]
    fn skin_delivered_before_the_text_asks_is_kept() {
        // Skin already requested by the head of an item (same property, so same key) and delivered
        // before the message: the skin queue will not send it again, the text's head must take it over.
        let mut o = objects();
        let key = 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10u128;
        o.skin(key, &Image { width: 64, height: 64, rgba: vec![7; 64 * 64 * 4] });
        assert_eq!(o.head_key(true, key, Some((key, "e30=")), ""), (key, true, 1));
        // Requested anyway once (the queue decides).
        assert_eq!(o.wanted, vec![(key, "e30=".to_owned())]);
    }

    /// Two players' heads asking for the same skin: until it arrives, each shows the default skin
    /// of its own player, then both share the skin.
    #[test]
    fn heads_waiting_for_one_skin_keep_their_default_skins() {
        let mut o = objects();
        let request = Some((9, "e30="));
        assert_eq!(o.head_key(true, 1, request, ""), (1, true, 0));
        assert_eq!(o.head_key(true, 2, request, ""), (2, true, 0));
        assert_eq!(o.wanted.len(), 1, "requested once");
        o.skin(9, &Image { width: 64, height: 64, rgba: vec![7; 64 * 64 * 4] });
        assert_eq!(o.head_key(true, 1, request, ""), (9, true, 1));
        assert_eq!(o.head_key(true, 2, request, ""), (9, true, 1));
    }

    #[test]
    fn slot_drawn_in_this_frame_is_never_evicted() {
        let mut slots: Vec<(Option<u8>, u64)> = vec![(Some(1), 5), (Some(2), 4)];
        assert_eq!(victim(&mut slots, 2, 6), Some(1));
        assert_eq!(victim(&mut slots, 2, 4), Some(0));
        slots[0].1 = 4;
        assert_eq!(victim(&mut slots, 2, 4), None);
        assert_eq!(victim(&mut slots, 3, 4), Some(2));
    }
}
