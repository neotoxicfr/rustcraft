//! Files of the game that the families drawn with the packs read whole. Only those of the families that the packs replace
//! are made, and they go with them. The atlases are in `atlas.rs`, the images of the interface in `gui.rs`.

use std::collections::BTreeMap;

use rc_assets::Assets;
use rc_assets::texture::Image;
use wgpu::util::DeviceExt;

use super::draws::{Sampling, Texture};
use super::pipelines::Family;

/// Those of `textures/`, without `.png`.
pub(crate) const END_SKY: &str = "environment/end_sky";
pub(crate) const PORTAL: &str = "entity/end_portal/end_portal";
/// Of the beacons, of the gateways of the End.
pub(crate) const BEAMS: [&str; 2] = ["entity/beacon/beacon_beam", "entity/end_portal/end_gateway_beam"];
pub(crate) const FORCE_FIELD: &str = "misc/forcefield";
pub(crate) const RAIN: &str = "environment/rain";
pub(crate) const SNOW: &str = "environment/snow";
/// By stage; then the same on what blends, under improved transparency.
pub(crate) const CRACKS: [&str; 20] = [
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
    "block/destroy_oit_stage_0",
    "block/destroy_oit_stage_1",
    "block/destroy_oit_stage_2",
    "block/destroy_oit_stage_3",
    "block/destroy_oit_stage_4",
    "block/destroy_oit_stage_5",
    "block/destroy_oit_stage_6",
    "block/destroy_oit_stage_7",
    "block/destroy_oit_stage_8",
    "block/destroy_oit_stage_9",
];

/// Files that a family reads.
fn files_of(family: Family) -> &'static [&'static str] {
    match family {
        Family::Sky => &[END_SKY],
        Family::WorldBorder => &[FORCE_FIELD],
        Family::Beams => &BEAMS,
        Family::Portals => &[END_SKY, PORTAL],
        Family::Cracks => &CRACKS,
        Family::Weather => &[RAIN, SNOW],
        _ => &[],
    }
}

/// How many times a file may be reduced.
fn levels_of(file: &str) -> u32 {
    if file == FORCE_FIELD { 4 } else { 0 }
}

#[derive(Default)]
pub(crate) struct Images(BTreeMap<&'static str, (wgpu::TextureView, Sampling)>);

impl Images {
    /// Adds what `family` reads.
    pub(super) fn add(&mut self, family: Family, card: (&wgpu::Device, &wgpu::Queue), assets: &Assets) {
        for name in files_of(family) {
            self.0.entry(name).or_insert_with(|| file(card, assets, name, levels_of(name)));
        }
    }

    /// A file under the name that a program gives it, read the way its `.mcmeta` says.
    pub fn file<'a>(&'a self, file: &str, name: &'a str) -> Option<Texture<'a>> {
        let (view, sampling) = self.0.get(file)?;
        Some(Texture { name, view, sampling: *sampling })
    }

    /// Names of what is on the card.
    #[cfg(test)]
    pub(super) fn names(&self) -> Vec<&'static str> {
        self.0.keys().copied().collect()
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
fn file(
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    assets: &Assets,
    name: &str,
    levels: u32,
) -> (wgpu::TextureView, Sampling) {
    let path = format!("assets/minecraft/textures/{name}.png");
    let choices = match assets.read(&format!("{path}.mcmeta")) {
        Some(bytes) => choices(&bytes),
        None => Some((false, false)),
    };
    let limit = device.limits().max_texture_dimension_2d;
    let image = assets.image(&path).filter(|image| image.width.max(image.height) <= limit);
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
        texture_binding_view_dimension: None,
    };
    let texels: Vec<u8> = images.into_iter().flat_map(|image| image.rgba).collect();
    let texture = device.create_texture_with_data(queue, &desc, Default::default(), &texels);
    let reduced = levels > 0;
    let sampling = Sampling {
        repeat: !clamp,
        smooth_when_small: blur || reduced,
        smooth_when_large: blur,
        mipmaps: reduced,
        anisotropy: 0,
    };
    (texture.create_view(&Default::default()), sampling)
}
