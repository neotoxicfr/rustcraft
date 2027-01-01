//! Entity texture sheet loaded on demand: the PNGs stay compressed in memory,
//! a texture is decoded and placed (1024-pixel shelves) only on its first use. The
//! sheet doubles in height when full (contents copied on the GPU). Rectangles in
//! pixels: the shader normalizes them by the texture size, so a growth does not
//! invalidate them.

use hashbrown::HashMap;
use std::sync::Arc;

use rc_assets::source::Assets;

use rc_assets::texture::Image;

const W: u32 = 1024;

/// Pending entity texture: path in the resources (PNG read and decoded on first use, whole
/// however tall), the same for an animated sprite with its `.png.mcmeta` (its first frame at the
/// declared size), compressed PNG, or decoded image (item sprites, downloaded skins).
pub enum Source {
    Asset(String),
    AnimatedAsset(String, serde_json::Value),
    #[allow(dead_code)]
    Png(Vec<u8>),
    Image(Image),
}

pub struct EntityAtlas {
    sources: HashMap<String, Source>,
    /// Resources read on demand (`Source::Asset`).
    assets: Option<Arc<Assets>>,
    /// Rectangle in pixels (x, y, width, height), `None`: texture not found or unreadable.
    rects: HashMap<String, Option<[f32; 4]>>,
    /// Shelf cursor: x, y, shelf height.
    cursor: (u32, u32, u32),
    /// Wanted height (the texture follows on upload).
    height: u32,
    pending: Vec<(u32, u32, Image)>,
    /// Current frames of the animated textures: the first `frames_waiting` await the upload, the
    /// others keep their buffers for the next ones.
    frames: Vec<(u32, u32, Image)>,
    frames_waiting: usize,
    tex: Option<wgpu::Texture>,
    view: Option<wgpu::TextureView>,
    /// Changes with every new texture (binding to redo).
    pub generation: u32,
}

impl EntityAtlas {
    pub fn new(sources: HashMap<String, Source>, assets: Option<Arc<Assets>>) -> Self {
        EntityAtlas {
            sources,
            assets,
            rects: HashMap::new(),
            cursor: (0, 0, 0),
            height: 256,
            pending: Vec::new(),
            frames: Vec::new(),
            frames_waiting: 0,
            tex: None,
            view: None,
            generation: 0,
        }
    }

    /// Adds an image (downloaded skin…) under a name, if it is not already placed. A name whose
    /// earlier load failed (unreadable or missing texture) takes the new image.
    pub fn insert(&mut self, name: &str, img: Image) {
        if self.rects.get(name).is_some_and(Option::is_some) {
            return;
        }
        self.rects.remove(name);
        self.sources.insert(name.to_owned(), Source::Image(img));
    }

    /// Rewrites an already placed area (modified map texture), uploaded at the next `flush`.
    pub fn write(&mut self, x: u32, y: u32, img: Image) {
        self.pending.push((x, y, img));
    }

    /// Rectangle of an already placed texture (without loading it otherwise).
    pub fn placed(&self, name: &str) -> Option<[f32; 4]> {
        self.rects.get(name).copied().flatten()
    }

    /// Known texture (without loading it).
    pub fn contains(&self, name: &str) -> bool {
        self.sources.contains_key(name) || self.rects.get(name).is_some_and(Option::is_some)
    }

    /// Rectangle of a texture, loaded and placed on the first call.
    pub fn rect(&mut self, name: &str) -> Option<[f32; 4]> {
        if let Some(r) = self.rects.get(name) {
            return *r;
        }
        let img = match self.sources.remove(name)? {
            Source::Asset(path) => self.assets.as_ref()?.image(&path),
            Source::AnimatedAsset(path, meta) => self.assets.as_ref()?.image(&path).map(|i| i.still(Some(&meta))),
            Source::Png(bytes) => Image::decode_png(&bytes),
            Source::Image(i) => Some(i),
        };
        let r = img.map(|img| self.place(img));
        self.rects.insert(name.to_owned(), r);
        r
    }

    fn place(&mut self, img: Image) -> [f32; 4] {
        let (w, h) = (img.width.min(W), img.height);
        let (mut x, mut y, mut row) = self.cursor;
        if x + w > W {
            x = 0;
            y += row;
            row = 0;
        }
        while y + h > self.height {
            self.height *= 2;
        }
        self.cursor = (x + w, y, row.max(h));
        let r = [x as f32, y as f32, w as f32, h as f32];
        self.pending.push((x, y, img));
        r
    }

    /// Rewrites the whole area (x, y, width, height) of an animated texture with `rgba`, its
    /// current frame, uploaded at the next `flush`. The pixels go into a buffer already uploaded, or
    /// over the frame of the same texture still waiting (nothing drawn meanwhile): no allocation
    /// once every animated texture has its buffer.
    pub fn write_frame(&mut self, [x, y, width, height]: [u32; 4], rgba: &[u8]) {
        let waiting = self.frames_waiting;
        let slot = self.frames[..waiting].iter().position(|f| (f.0, f.1) == (x, y)).unwrap_or(waiting);
        if slot == self.frames.len() {
            self.frames.push((x, y, Image { width, height, rgba: Vec::new() }));
        }
        let (at_x, at_y, frame) = &mut self.frames[slot];
        (*at_x, *at_y, frame.width, frame.height) = (x, y, width, height);
        frame.rgba.clear();
        frame.rgba.extend_from_slice(rgba);
        self.frames_waiting = waiting.max(slot + 1);
    }

    /// Upload of the textures placed since the last call; new texture (contents copied) if
    /// the sheet grew. Returns true if the view changed.
    pub fn flush(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        let old_h = self.tex.as_ref().map_or(0, wgpu::Texture::height);
        let mut changed = false;
        if old_h < self.height {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("entity textures"),
                size: wgpu::Extent3d { width: W, height: self.height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            if let Some(old) = &self.tex {
                let mut enc = device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("entity textures") });
                enc.copy_texture_to_texture(
                    old.as_image_copy(),
                    tex.as_image_copy(),
                    wgpu::Extent3d { width: W, height: old_h, depth_or_array_layers: 1 },
                );
                queue.submit([enc.finish()]);
            }
            self.view = Some(tex.create_view(&Default::default()));
            self.tex = Some(tex);
            self.generation += 1;
            changed = true;
        }
        let tex = self.tex.as_ref().expect("created above");
        let upload = |x: u32, y: u32, img: &Image| {
            let w = img.width.min(W);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &img.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(img.width * 4),
                    rows_per_image: Some(img.height),
                },
                wgpu::Extent3d { width: w, height: img.height, depth_or_array_layers: 1 },
            );
        };
        for (x, y, img) in self.pending.drain(..) {
            upload(x, y, &img);
        }
        // After the placements: a texture is placed before its first frame is written over it.
        for (x, y, frame) in &self.frames[..std::mem::take(&mut self.frames_waiting)] {
            upload(*x, *y, frame);
        }
        changed
    }

    /// Name and rectangle of the texture placed over this pixel.
    pub(crate) fn at(&self, [x, y]: [f32; 2]) -> Option<(&str, [f32; 4])> {
        let over = |[left, top, w, h]: [f32; 4]| (left..left + w).contains(&x) && (top..top + h).contains(&y);
        self.rects.iter().find_map(|(name, rect)| Some((name.as_str(), rect.filter(|rect| over(*rect))?)))
    }

    /// Resources the textures come from.
    pub(crate) fn assets(&self) -> Option<&Assets> {
        self.assets.as_deref()
    }

    /// Sheet of the entity textures placed so far.
    pub(crate) fn sheet(&self) -> Option<&wgpu::Texture> {
        self.tex.as_ref()
    }

    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.view.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames of animated textures: only the last one of a texture awaits the upload, however long
    /// nothing is drawn, and an uploaded buffer serves again for the next frames.
    #[test]
    fn animated_frames_reuse_their_buffers() {
        let mut atlas = EntityAtlas::new(HashMap::new(), None);
        let (first, second) = ([0, 0, 2, 2], [2, 0, 1, 1]);
        for tick in 0..100u8 {
            atlas.write_frame(first, &[tick; 16]);
            atlas.write_frame(second, &[tick + 100; 4]);
        }
        let waiting = |atlas: &EntityAtlas| -> Vec<(u32, u32, Vec<u8>)> {
            atlas.frames[..atlas.frames_waiting].iter().map(|(x, y, i)| (*x, *y, i.rgba.clone())).collect()
        };
        assert_eq!(waiting(&atlas), [(0, 0, vec![99; 16]), (2, 0, vec![199; 4])]);
        let Some((device, queue)) = crate::render::upload::tests::gpu() else { return };
        let buffers = |atlas: &EntityAtlas| atlas.frames.iter().map(|f| f.2.rgba.as_ptr()).collect::<Vec<_>>();
        let kept = buffers(&atlas);
        atlas.flush(&device, &queue);
        assert_eq!(waiting(&atlas), [], "uploaded");
        // One texture alone changes this time, in the buffer of the other.
        atlas.write_frame(second, &[7; 4]);
        assert_eq!(waiting(&atlas), [(2, 0, vec![7; 4])]);
        assert_eq!(buffers(&atlas), kept, "buffer allocated again");
    }

    fn pixel(v: u8) -> Image {
        Image { width: 1, height: 1, rgba: vec![v; 4] }
    }

    /// A texture that failed to load does not block a later valid image under the same name; a
    /// placed one is kept.
    #[test]
    fn insert_replaces_a_failed_load_only() {
        let mut atlas = EntityAtlas::new(HashMap::new(), None);
        atlas.sources.insert("skin".into(), Source::Png(b"not a png".to_vec()));
        assert_eq!(atlas.rect("skin"), None);
        assert_eq!(atlas.rect("skin"), None, "the failure is remembered");
        atlas.insert("skin", pixel(7));
        let placed = atlas.rect("skin").expect("valid image placed after the failure");
        atlas.insert("skin", pixel(9));
        assert_eq!(atlas.rect("skin"), Some(placed));
        assert_eq!(atlas.pending.len(), 1, "the second insert of a placed name is ignored");
        assert_eq!(atlas.pending[0].2.rgba, vec![7; 4]);
    }
}
