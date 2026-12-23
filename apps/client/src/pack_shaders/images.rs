//! Images of the game that the families drawn with the packs read: atlases, and files used whole. Only those of the
//! families that the packs replace are made, and they go with them.

use std::collections::BTreeMap;

use rc_assets::Assets;
use rc_assets::texture::Image;
use rc_pack_shaders::{Atlas, AtlasSettings};
use wgpu::util::DeviceExt;

use super::atlas::{SpriteAtlas, SpritePrograms};
use super::draws::{Sampling, Texture};
use super::pipelines::Family;
use super::uniforms::FrameValues;

pub(crate) const CELESTIALS: &str = "minecraft:celestials";
/// Those of `textures/`, without `.png`.
pub(crate) const END_SKY: &str = "environment/end_sky";
pub(crate) const PORTAL: &str = "entity/end_portal/end_portal";
/// Of the beacons, of the gateways of the End.
pub(crate) const BEAMS: [&str; 2] = ["entity/beacon/beacon_beam", "entity/end_portal/end_gateway_beam"];
pub(crate) const FORCE_FIELD: &str = "misc/forcefield";
/// By stage.
pub(crate) const CRACKS: [&str; 10] = [
    "block/destroy_stage_0",
    "block/destroy_stage_1",
    "block/destroy_stage_2",
    "block/destroy_stage_3",
    "block/destroy_stage_4",
    "block/destroy_stage_5",
    "block/destroy_stage_6",
    "block/destroy_stage_7",
    "block/destroy_stage_8",
    "block/destroy_stage_9",
];

/// Atlases that a family reads.
fn atlases_of(family: Family) -> &'static [&'static str] {
    match family {
        Family::Sky => &[CELESTIALS],
        _ => &[],
    }
}

/// Files that a family reads.
fn files_of(family: Family) -> &'static [&'static str] {
    match family {
        Family::Sky => &[END_SKY],
        Family::WorldBorder => &[FORCE_FIELD],
        Family::Beams => &BEAMS,
        Family::Portals => &[END_SKY, PORTAL],
        Family::Cracks => &CRACKS,
        _ => &[],
    }
}

/// How many times a file may be reduced.
fn levels_of(file: &str) -> u32 {
    if file == FORCE_FIELD { 4 } else { 0 }
}

/// What the images are made with.
pub(crate) struct Maker<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub assets: &'a Assets,
    pub settings: AtlasSettings,
}

/// Makes the programs that draw the atlases, which read this block: the values of the frame.
pub(super) type MakePrograms<'a> = &'a dyn Fn(&wgpu::Buffer) -> Result<SpritePrograms, String>;

#[derive(Default)]
pub(crate) struct Images {
    sprites: Option<Sprites>,
    files: BTreeMap<&'static str, (wgpu::TextureView, Sampling)>,
}

struct Sprites {
    programs: SpritePrograms,
    /// Values of the frame, for the programs.
    globals: wgpu::Buffer,
    atlases: BTreeMap<&'static str, (SpriteAtlas, wgpu::TextureView)>,
}

impl Images {
    /// Adds what `family` reads. `Err`: it cannot be drawn with the packs.
    pub(super) fn add(&mut self, family: Family, maker: &Maker<'_>, programs: MakePrograms<'_>) -> Result<(), String> {
        for id in atlases_of(family) {
            let sprites = match &mut self.sprites {
                Some(sprites) => sprites,
                none => none.insert(Sprites::new(maker.device, programs)?),
            };
            if !sprites.atlases.contains_key(id) {
                let places = Atlas::load(maker.assets, id, maker.settings)?;
                let atlas = SpriteAtlas::new(maker.device, maker.queue, &sprites.programs, places)?;
                let view = atlas.texture.create_view(&Default::default());
                sprites.atlases.insert(id, (atlas, view));
            }
        }
        for name in files_of(family) {
            self.files.entry(name).or_insert_with(|| file(maker, name, levels_of(name)));
        }
        Ok(())
    }

    /// One more tick of the animated images, which `values` accompany.
    pub fn tick(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, values: &FrameValues) {
        let Some(Sprites { programs, globals, atlases }) = &mut self.sprites else { return };
        let mut animated = atlases.values_mut().filter(|(atlas, _)| atlas.is_animated()).peekable();
        if animated.peek().is_some() {
            queue.write_buffer(globals, 0, &values.globals());
            let mut encoder = device.create_command_encoder(&Default::default());
            animated.for_each(|(atlas, _)| atlas.tick(device, programs, &mut encoder));
            queue.submit([encoder.finish()]);
        }
    }

    pub fn places(&self, atlas: &str) -> Option<&Atlas> {
        Some(&self.sprites.as_ref()?.atlases.get(atlas)?.0.places)
    }

    /// An atlas under the name that a program gives it: its exact texels.
    pub fn atlas<'a>(&'a self, atlas: &str, name: &'a str) -> Option<Texture<'a>> {
        let (atlas, view) = self.sprites.as_ref()?.atlases.get(atlas)?;
        Some(Texture { name, view, sampling: Sampling { mipmaps: atlas.places.levels > 0, ..Default::default() } })
    }

    /// A file under the name that a program gives it, read the way its `.mcmeta` says.
    pub fn file<'a>(&'a self, file: &str, name: &'a str) -> Option<Texture<'a>> {
        let (view, sampling) = self.files.get(file)?;
        Some(Texture { name, view, sampling: *sampling })
    }

    /// Names of what is on the card.
    #[cfg(test)]
    pub(super) fn names(&self) -> Vec<&'static str> {
        let atlases = self.sprites.iter().flat_map(|sprites| sprites.atlases.keys());
        atlases.chain(self.files.keys()).copied().collect()
    }
}

impl Sprites {
    fn new(device: &wgpu::Device, programs: MakePrograms<'_>) -> Result<Sprites, String> {
        let globals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sprites of an atlas: values of the frame"),
            contents: &FrameValues::default().globals(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Ok(Sprites { programs: programs(&globals)?, globals, atlases: BTreeMap::new() })
    }
}

/// Blend of the texels, and stop at the edges, as a `.mcmeta` asks. `None`: the game cannot read it, and has no image.
fn choices(meta: &[u8]) -> Option<(bool, bool)> {
    let meta = rc_assets::packs::meta_json(meta)?;
    let Some(section) = meta.get("texture") else { return Some((false, false)) };
    let choice = |key| section.get(key).filter(|v| !v.is_null()).map_or(Some(false), serde_json::Value::as_bool);
    section.as_object()?;
    choice("blur").zip(choice("clamp"))
}

/// `textures/<name>.png`, reduced up to `levels` times; one that cannot be read is the missing texture, like in the game.
fn file(maker: &Maker<'_>, name: &str, levels: u32) -> (wgpu::TextureView, Sampling) {
    let path = format!("assets/minecraft/textures/{name}.png");
    let choices = match maker.assets.read(&format!("{path}.mcmeta")) {
        Some(bytes) => choices(&bytes),
        None => Some((false, false)),
    };
    let limit = maker.device.limits().max_texture_dimension_2d;
    let image = maker.assets.image(&path).filter(|image| image.width.max(image.height) <= limit);
    let read = image.zip(choices);
    let (image, (blur, clamp)) = read.unwrap_or_else(|| (Image::missing(16), (false, false)));
    let halves = image.width.trailing_zeros().min(image.height.trailing_zeros());
    let sizes = wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 };
    let images = match levels.min(halves) {
        0 => vec![image],
        levels => rc_assets::mip::generate(image, levels, rc_assets::mip::Strategy::Auto, 0.0),
    };
    let desc = wgpu::TextureDescriptor {
        label: Some(name),
        size: sizes,
        mip_level_count: images.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let texels: Vec<u8> = images.into_iter().flat_map(|image| image.rgba).collect();
    let texture = maker.device.create_texture_with_data(maker.queue, &desc, Default::default(), &texels);
    let reduced = levels > 0;
    let sampling =
        Sampling { repeat: !clamp, smooth_when_small: blur || reduced, smooth_when_large: blur, mipmaps: reduced };
    (texture.create_view(&Default::default()), sampling)
}
