//! Images that the interface shows, for the shaders of the packs: like in the game, its sprites are on atlases and every
//! other texture is an image of its own, whole. None exists for packs that replace nothing there.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use hashbrown::HashMap;
use rc_assets::Assets;
use rc_assets::gui::{GuiAtlas, Sprite};
use rc_assets::texture::{Image, load_still_with_meta};
use rc_pack_shaders::{Atlas, AtlasSettings};
use wgpu::util::DeviceExt;

use super::PackShaderSources;
use super::atlas::{self, Atlases};
use super::draws::Sampling;
use super::pipelines::{Family, replaced_in};

/// Sky of the End and what shines in it, behind the loading screen, in our own atlas.
pub(crate) const END_IMAGES: [&str; 2] = ["tex/environment/end_sky", "tex/entity/end_portal/end_portal"];
/// Seen through the smoothed edges of its two halves, whatever its file says.
const LOGO: &str = "tex/gui/title/mojangstudios";

/// Images of the programs of the packs, read with the resources.
#[derive(Default)]
pub(crate) struct PackImages {
    /// By identifier.
    pub atlases: BTreeMap<&'static str, Atlas>,
    /// What they were made with.
    pub settings: AtlasSettings,
    /// By name in our own atlas, or by identifier for those that are not there.
    pub alone: Vec<(String, Image, Sampling)>,
}

impl PackImages {
    /// `None`: nothing of `drawn` that reads one is replaced. `Err`: the game fails to load its resources. `ours`: our own
    /// atlas of the interface; `others`: identifiers of textures that it does not hold.
    pub fn load(
        assets: &Assets,
        shaders: &PackShaderSources,
        drawn: &[Family],
        settings: AtlasSettings,
        (ours, others): (&GuiAtlas, &[String]),
    ) -> Result<Option<PackImages>, String> {
        if shaders.unjudged.is_some() {
            return Ok(None);
        }
        let replaced = |family: &Family| !replaced_in(&shaders.replaced, *family).is_empty();
        let families: Vec<Family> = drawn.iter().copied().filter(replaced).collect();
        let ids: BTreeSet<&str> = families.iter().flat_map(|family| atlas::read_by(*family)).copied().collect();
        let atlases = atlas::read(assets, &ids.into_iter().collect::<Vec<_>>(), settings)?;
        let everything = families.contains(&Family::Interface);
        let mut alone = Vec::new();
        for (name, sprite) in &ours.sprites {
            let wanted = everything || families.contains(&Family::Portals) && END_IMAGES.contains(&name.as_str());
            if !wanted || name.starts_with("dyn/") || in_an_atlas(name).is_some() {
                continue;
            }
            let meta = file(name).and_then(|file| assets.read(&format!("{file}.mcmeta")));
            let meta = meta.and_then(|bytes| serde_json::from_slice(&bytes).ok());
            let mut sampling = sampling(meta.as_ref());
            if name == LOGO {
                sampling = Sampling { smooth_when_small: true, smooth_when_large: true, ..Default::default() };
            }
            alone.push((name.clone(), cut(&ours.image, sprite), sampling));
        }
        for id in others.iter().filter(|_| everything) {
            let (ns, path) = rc_assets::source::split_id(id);
            if let Some((image, meta)) = load_still_with_meta(assets, &format!("assets/{ns}/textures/{path}.png")) {
                alone.push((format!("{ns}:{path}"), image, sampling(meta.as_ref())));
            }
        }
        let some = !atlases.is_empty() || !alone.is_empty();
        Ok(some.then_some(PackImages { atlases, settings, alone }))
    }
}

/// How the game reads a texture that is not in an atlas: it goes on past its edges, unless its file says otherwise.
fn sampling(meta: Option<&serde_json::Value>) -> Sampling {
    let said = |key: &str| meta.and_then(|m| m.get("texture")?.get(key)?.as_bool()).unwrap_or(false);
    let smooth = said("blur");
    Sampling { repeat: !said("clamp"), smooth_when_small: smooth, smooth_when_large: smooth, ..Default::default() }
}

/// Atlas of the game that holds a sprite of ours, and its name there; `None`: it is an image of its own. The frames of an
/// animated one are the same sprite there, drawn again as time goes by.
fn in_an_atlas(name: &str) -> Option<(&'static str, String)> {
    let sprite = name.split_once('#').map_or(name, |(name, _)| name);
    if let Some(pattern) = sprite.strip_prefix("banner/") {
        return Some(("minecraft:banner_patterns", format!("minecraft:entity/banner/{pattern}")));
    }
    if let Some(icon) = sprite.strip_prefix("map_deco/") {
        return Some(("minecraft:map_decorations", format!("minecraft:{icon}")));
    }
    if ["container_bg/", "bg/", "tex/", "dyn/", "rustcraft/"].iter().any(|folder| sprite.starts_with(folder)) {
        return None;
    }
    let id = if sprite.contains(':') { sprite.to_owned() } else { format!("minecraft:{sprite}") };
    Some(("minecraft:gui", id))
}

/// File of a sprite of ours that is an image of its own; `None`: drawn by us, or a frame of an animation.
fn file(name: &str) -> Option<String> {
    let folders = [("container_bg/", "gui/container/"), ("bg/", "gui/"), ("tex/", "")];
    let (folder, rest) = folders.iter().find_map(|(ours, folder)| Some((folder, name.strip_prefix(ours)?)))?;
    (!rest.contains('#')).then(|| format!("assets/minecraft/textures/{folder}{rest}.png"))
}

fn cut(image: &Image, s: &Sprite) -> Image {
    let rows = image.rgba.chunks_exact(image.width as usize * 4).skip(s.y as usize).take(s.height as usize);
    let rgba = rows.flat_map(|row| &row[s.x as usize * 4..][..s.width as usize * 4]).copied().collect();
    Image { width: s.width, height: s.height, rgba }
}

/// Where a sprite is, on the card.
pub(crate) struct Shown {
    /// Empty: a place of ours that nothing was written in yet.
    image: OnceCell<(wgpu::Texture, wgpu::TextureView)>,
    pub sampling: Sampling,
    /// Of the whole image: left, top, right, bottom.
    pub place: [f32; 4],
}

impl Shown {
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.image.get().map(|(_, view)| view)
    }

    /// New texels, in an image of its own.
    pub fn write(&self, device: &wgpu::Device, queue: &wgpu::Queue, (width, height): (u32, u32), rgba: &[u8]) {
        let (texture, _) = self.image.get_or_init(|| {
            let image = Image { width, height, rgba: rgba.to_owned() };
            on_the_card(device, queue, &image)
        });
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * width), rows_per_image: None };
        queue.write_texture(texture.as_image_copy(), rgba, layout, texture.size());
    }
}

/// Every image of the interface on the card.
pub(crate) struct ScreenImages {
    pub list: Vec<Shown>,
    /// Ranks of those that are not sprites of ours, by identifier.
    pub others: HashMap<String, u32>,
    /// Ranks by place in our own atlas.
    pub sprites: HashMap<(u32, u32), u32>,
    /// Ranks of those that are in an atlas: its identifier, their name there.
    in_atlases: HashMap<(&'static str, String), u32>,
}

impl ScreenImages {
    /// `ours`: the sprites of our own atlas as it is on the card.
    pub fn new(
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        alone: &[(String, Image, Sampling)],
        atlases: Option<&Atlases>,
        ours: &HashMap<String, Sprite>,
    ) -> ScreenImages {
        let mut list = Vec::new();
        let mut add = |shown| {
            list.push(shown);
            list.len() as u32 - 1
        };
        let limit = device.limits().max_texture_dimension_2d;
        let mut others = HashMap::new();
        for (name, image, sampling) in alone {
            let small = (image.width.max(image.height) > limit).then(|| image.resized(limit));
            let image = OnceCell::from(on_the_card(device, queue, small.as_ref().unwrap_or(image)));
            others.insert(name.clone(), add(Shown { image, sampling: *sampling, place: [0.0, 0.0, 1.0, 1.0] }));
        }
        let mut in_atlases = HashMap::new();
        let mut sprites = HashMap::new();
        for (name, sprite) in ours {
            let rank = if let Some(rank) = others.remove(name) {
                rank
            } else if let Some((id, name)) = in_an_atlas(name) {
                let Some(atlas) = atlases.and_then(|atlases| atlases.get(id)) else { continue };
                *in_atlases.entry((id, name)).or_insert_with_key(|(_, name)| add(in_atlas(atlas, name)))
            } else {
                let sampling = Sampling { repeat: true, ..Default::default() };
                add(Shown { image: OnceCell::new(), sampling, place: [0.0, 0.0, 1.0, 1.0] })
            };
            sprites.insert((sprite.x, sprite.y), rank);
        }
        ScreenImages { list, others, sprites, in_atlases }
    }

    /// Reads the sprites in `atlases`, made again.
    pub fn follow(&mut self, atlases: &Atlases) {
        for ((id, name), rank) in &self.in_atlases {
            if let Some(atlas) = atlases.get(id) {
                self.list[*rank as usize] = in_atlas(atlas, name);
            }
        }
    }
}

fn in_atlas((places, view): (&Atlas, &wgpu::TextureView), name: &str) -> Shown {
    let image = OnceCell::from((view.texture().clone(), view.clone()));
    Shown { image, sampling: Sampling::default(), place: places.uv(places.sprite(name)) }
}

fn on_the_card(device: &wgpu::Device, queue: &wgpu::Queue, image: &Image) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("image of the interface for the shaders of packs"),
            size: wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &image.rgba,
    );
    let view = texture.create_view(&Default::default());
    (texture, view)
}
