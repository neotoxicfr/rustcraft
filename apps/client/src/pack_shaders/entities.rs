//! How the game draws the entities, the items and the blocks that are not part of the terrain, for the shaders of the
//! packs: its materials, the images its programs read and the order of the faces. The faces themselves come from
//! `entity_render/handover.rs`.

use std::f32::consts::PI;

use glam::{Mat4, Vec3};

use super::atlas::Atlases;
use super::draws::{Layer, Sampling, Texture, Vertices};
use super::pipelines::{Family, PackShaders};
use super::uniforms::{Block, Transforms};
use super::vertices::Vertex;

/// A way to draw a face: one pipeline of the game, and what it is used with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Material {
    Solid,
    SolidGlint,
    /// Paintings and frames, a little further than they are: what hangs there comes in front.
    SolidBehind,
    Cutout,
    CutoutCulled,
    /// A little nearer than it is, like all that follows down to [`Material::Cracks`].
    CutoutNearer,
    Dissolving,
    Worn,
    WornGlint,
    WornDecal,
    /// Of the armour of a wolf.
    Cracks,
    /// Of a banner or a shield.
    Pattern,
    /// Over the patterns of a shield, over the trim of an armour.
    ShieldGlint,
    TrimGlint,
    CrystalBeam,
    Shadow,
    Translucent,
    TranslucentCulled,
    Emissive,
    Eyes,
    Wind,
    Swirl,
    /// Inside of a boat: draws nothing, hides the water.
    WaterMask,
    /// Of a glowing entity, in the colour of its team.
    Shape,
    ShapeCulled,
    /// Items, and the blocks shown like them: held, in a minecart, on a display.
    Item,
    ItemGlint,
    /// Of a compass or a clock: the glint has its own places on the faces.
    ItemGlintSpecial,
    ItemTranslucent,
    ItemTranslucentGlint,
    ItemTranslucentGlintSpecial,
    /// Blocks on their way: they fall, or a piston pushes them.
    Block,
    BlockCutout,
    BlockTranslucent,
}

/// When a material is drawn, whatever the entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Stage {
    Solid,
    /// Blended, but among the solid ones, which it lies on.
    OnSolid,
    Translucent,
    /// After everything that blends.
    Last,
}

impl Material {
    /// Last part of the name of its pipeline.
    pub fn pipeline(self) -> &'static str {
        match self {
            Material::Solid => "entity_solid",
            Material::SolidGlint => "entity_solid_glint",
            Material::SolidBehind => "entity_solid_offset_forward",
            Material::Cutout => "entity_cutout",
            Material::CutoutCulled => "entity_cutout_cull",
            Material::CutoutNearer => "entity_cutout_z_offset",
            Material::Dissolving => "entity_cutout_dissolve",
            Material::Worn => "armor_cutout_no_cull",
            Material::WornGlint => "armor_cutout_no_cull_glint",
            Material::WornDecal => "armor_decal_cutout_no_cull",
            Material::Cracks => "armor_translucent",
            Material::Pattern => "banner_pattern",
            Material::ShieldGlint | Material::TrimGlint => "glint",
            Material::CrystalBeam => "end_crystal_beam",
            Material::Shadow => "entity_shadow",
            Material::Translucent => "entity_translucent",
            Material::TranslucentCulled => "entity_translucent_cull",
            Material::Emissive => "entity_translucent_emissive",
            Material::Eyes => "eyes",
            Material::Wind => "breeze_wind",
            Material::Swirl => "energy_swirl",
            Material::WaterMask => "water_mask",
            Material::Shape => "outline_no_cull",
            Material::ShapeCulled => "outline_cull",
            Material::Item => "item_cutout",
            Material::ItemGlint => "item_cutout_glint",
            Material::ItemGlintSpecial => "item_cutout_glint_special",
            Material::ItemTranslucent => "item_translucent",
            Material::ItemTranslucentGlint => "item_translucent_glint",
            Material::ItemTranslucentGlintSpecial => "item_translucent_glint_special",
            Material::Block => "solid_block",
            Material::BlockCutout => "cutout_block",
            Material::BlockTranslucent => "translucent_block",
        }
    }

    pub fn family(self) -> Family {
        use Material::*;
        match self {
            Item
            | ItemGlint
            | ItemGlintSpecial
            | ItemTranslucent
            | ItemTranslucentGlint
            | ItemTranslucentGlintSpecial
            | Block
            | BlockCutout
            | BlockTranslucent => Family::Items,
            _ => Family::Entities,
        }
    }

    /// Of an item, by what it shines with: nothing, a glint, that of the compasses.
    pub fn of_item(translucent: bool, shine: Shine) -> Material {
        match (translucent, shine) {
            (false, Shine::Not) => Material::Item,
            (false, Shine::Glint) => Material::ItemGlint,
            (false, Shine::Special) => Material::ItemGlintSpecial,
            (true, Shine::Not) => Material::ItemTranslucent,
            (true, Shine::Glint) => Material::ItemTranslucentGlint,
            (true, Shine::Special) => Material::ItemTranslucentGlintSpecial,
        }
    }

    /// Its vertices say where the glint is.
    pub fn places_its_glint(self) -> bool {
        matches!(self, Material::ItemGlintSpecial | Material::ItemTranslucentGlintSpecial)
    }

    pub fn stage(self) -> Stage {
        use Material::*;
        match self {
            Cracks | Pattern | ShieldGlint | TrimGlint => Stage::OnSolid,
            Shadow
            | Translucent
            | TranslucentCulled
            | Emissive
            | Eyes
            | Wind
            | Swirl
            | ItemTranslucent
            | ItemTranslucentGlint
            | ItemTranslucentGlintSpecial
            | BlockTranslucent => Stage::Translucent,
            WaterMask => Stage::Last,
            _ => Stage::Solid,
        }
    }

    /// Its faces are drawn from the farthest to the nearest.
    fn sorted(self) -> bool {
        use Material::*;
        matches!(
            self,
            Cracks
                | Pattern
                | Translucent
                | TranslucentCulled
                | Emissive
                | Eyes
                | Wind
                | Swirl
                | ItemTranslucent
                | ItemTranslucentGlint
                | ItemTranslucentGlintSpecial
                | BlockTranslucent
        )
    }

    /// What the distance from the eye is multiplied by, so that two faces at the same place do not fight.
    pub fn distance(self) -> f32 {
        use Material::*;
        match self {
            CutoutNearer | Worn | WornGlint | WornDecal | Cracks | TrimGlint | Shadow => 1.0 - 1.0 / 4096.0,
            SolidBehind => 1.0 + 1.0 / 4096.0,
            _ => 1.0,
        }
    }

    /// Repetitions of the glint over the image, and whether it is the one of the armours.
    pub fn glint(self) -> Option<(f32, bool)> {
        match self {
            Material::SolidGlint | Material::ShieldGlint => Some((0.5, false)),
            Material::WornGlint | Material::TrimGlint => Some((0.16, true)),
            Material::ItemGlint
            | Material::ItemGlintSpecial
            | Material::ItemTranslucentGlint
            | Material::ItemTranslucentGlintSpecial => Some((8.0, false)),
            _ => None,
        }
    }

    /// How it reads its image, if not like the others do.
    fn sampling(self) -> Option<Sampling> {
        #[cfg(test)]
        if LIKE_OURS.get() {
            return None;
        }
        // Like the terrain: its smaller images, seen from afar.
        matches!(self, Material::Block | Material::BlockCutout | Material::BlockTranslucent).then_some(Sampling {
            smooth_when_small: true,
            mipmaps: true,
            ..Default::default()
        })
    }
}

/// What an item shines with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shine {
    Not,
    Glint,
    /// Of the compasses and the clock.
    Special,
}

/// Where the image of the glint is read: `moved` is how far it went by now, in images.
pub(crate) fn glint_matrix(moved: [f32; 2], repeated: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(-moved[0], moved[1], 0.0))
        * Mat4::from_rotation_z(PI / 18.0)
        * Mat4::from_scale(Vec3::splat(repeated))
}

/// What a part of the frame is seen through.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    pub projection: Mat4,
    /// Turns the world in front of the eye, without moving it.
    pub rotation: Mat4,
    /// Place of the eye among the faces.
    pub eye: Vec3,
    pub fog: Option<&'a rc_env::Fog>,
    pub lights: [[f32; 3]; 2],
    /// The screens, where nothing gets smaller with the distance.
    pub flat: bool,
    /// Size of the image that it is drawn in; `None`: that of the frame.
    pub target: Option<(u32, u32)>,
    /// Left, top, width and height in pixels of what it may touch, when it is not the whole image.
    pub scissor: Option<[u32; 4]>,
}

/// Image on the card, and where the one of the entity is in it: left, top, right, bottom.
#[derive(Clone, Debug)]
pub(crate) struct Image {
    pub view: wgpu::TextureView,
    pub sampling: Sampling,
    pub place: [f32; 4],
}

impl Image {
    /// `at`: from 0 to 1 over the image of the entity.
    pub fn uv(&self, at: [f32; 2]) -> [f32; 2] {
        let [left, top, right, bottom] = self.place;
        if self.place == WHOLE {
            return at;
        }
        [left + (right - left) * at[0], top + (bottom - top) * at[1]]
    }
}

pub(crate) const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// Side of the image that the game draws the coloured trims of the armours in.
const TRIMS: u32 = 512;

/// The images that the entities have for themselves in the game, taken out of our sheet.
pub(crate) struct Images {
    /// Whiteness across, redness then nothing down.
    overlay: wgpu::TextureView,
    /// Light of what is in the interface: nothing of the world darkens it.
    pub white: wgpu::TextureView,
    /// The last one is being filled: next place, height of its row.
    trims: Vec<(wgpu::Texture, [u32; 3])>,
}

impl Images {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Images {
        let overlay = texture(device, 16, 16);
        let texels = (0..16).flat_map(|y| (0..16).map(move |x| overlay_texel(x, y)));
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64), rows_per_image: None };
        let texels: Vec<u8> = texels.flatten().collect();
        queue.write_texture(overlay.as_image_copy(), &texels, layout, overlay.size());
        let white = texture(device, 1, 1);
        queue.write_texture(white.as_image_copy(), &[255; 4], wgpu::TexelCopyBufferLayout::default(), white.size());
        let [overlay, white] = [overlay, white].map(|image| image.create_view(&Default::default()));
        Images { overlay, white, trims: Vec::new() }
    }

    /// Copies the part `[x, y, width, height]` of `sheet`: alone in an image, or among the trims of the armours.
    pub fn cut(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sheet: &wgpu::Texture,
        rect: [f32; 4],
        (trim, sampling): (bool, Sampling),
    ) -> Image {
        let [x, y, width, height] = rect.map(|c| c as u32);
        let (to, at) = if trim && width <= TRIMS && height <= TRIMS {
            self.place_of_trim(device, width, height)
        } else {
            (texture(device, width.max(1), height.max(1)), [0, 0])
        };
        copy(encoder, (sheet, [x, y]), (&to, at), [width, height]);
        let place = [at[0], at[1], at[0] + width, at[1] + height];
        let sides = [to.width(), to.height(), to.width(), to.height()];
        let place = std::array::from_fn(|i| place[i] as f32 / sides[i] as f32);
        Image { view: to.create_view(&Default::default()), sampling, place }
    }

    /// Copies the part `rect` of `sheet` once more, over what [`Images::cut`] made of it.
    pub fn cut_again(encoder: &mut wgpu::CommandEncoder, sheet: &wgpu::Texture, rect: [f32; 4], made: &Image) {
        let [x, y, width, height] = rect.map(|c| c as u32);
        let to = made.view.texture();
        let at = [made.place[0] * to.width() as f32, made.place[1] * to.height() as f32].map(|c| c.round() as u32);
        copy(encoder, (sheet, [x, y]), (to, at), [width, height]);
    }

    fn place_of_trim(&mut self, device: &wgpu::Device, width: u32, height: u32) -> (wgpu::Texture, [u32; 2]) {
        let fits = |[x, y, row]: [u32; 3]| {
            let (x, y, row) = if x + width > TRIMS { (0, y + row, 0) } else { (x, y, row) };
            (y + height <= TRIMS).then_some([x, y, row])
        };
        let place = self.trims.last().and_then(|(_, next)| fits(*next)).unwrap_or_else(|| {
            self.trims.push((texture(device, TRIMS, TRIMS), [0; 3]));
            [0; 3]
        });
        let (image, next) = self.trims.last_mut().expect("just made");
        *next = [place[0] + width, place[1], place[2].max(height)];
        (image.clone(), [place[0], place[1]])
    }
}

fn copy(
    encoder: &mut wgpu::CommandEncoder,
    (from, at): (&wgpu::Texture, [u32; 2]),
    (to, there): (&wgpu::Texture, [u32; 2]),
    [width, height]: [u32; 2],
) {
    let origin = |[x, y]: [u32; 2]| wgpu::Origin3d { x, y, z: 0 };
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo { origin: origin(at), ..from.as_image_copy() },
        wgpu::TexelCopyTextureInfo { origin: origin(there), ..to.as_image_copy() },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
}

fn texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("entity image for the shaders of packs"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// What is laid over an entity: red when it is hurt (first rows), whiter and whiter when it is about to blow up.
fn overlay_texel(x: u32, y: u32) -> [u8; 4] {
    if y < 8 { [255, 0, 0, 178] } else { [255, 255, 255, ((1.0 - x as f32 / 15.0 * 0.75) * 255.0) as u8] }
}

/// What the faces of a draw have in common.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look<'a> {
    pub material: Material,
    pub image: &'a Image,
    /// Image that eats a dissolving entity away.
    pub mask: Option<&'a Image>,
    /// The one of [`Material::glint`].
    pub glint: Option<&'a Image>,
    pub texture: Mat4,
}

/// Records faces for `layer`, by four vertices. `lightmap`: colours of the light levels.
pub(crate) fn draw(
    packs: &mut PackShaders,
    layer: Layer,
    view: &View<'_>,
    (images, lightmap): (&Images, &wgpu::TextureView),
    look: Look<'_>,
    vertices: &[Vertex],
) {
    let Look { material, image, mask, glint, texture } = look;
    // In improved transparency, on the depth of the water only.
    let hides_water = material == Material::WaterMask && packs.draws.in_stages();
    let name = if hides_water { "oit_water_mask" } else { material.pipeline() };
    let Some(pipeline) = packs.family(material.family()).and_then(|family| family.get(name)) else { return };
    let pipeline = pipeline.clone();
    let distance = if view.flat { 1.0 } else { material.distance() };
    let model_view = view.rotation * Mat4::from_scale(Vec3::splat(distance));
    packs.draws.set(Block::Projection(view.projection));
    packs.draws.set(Block::Fog(view.fog));
    packs.draws.set(Block::Lights(view.lights));
    packs.draws.set(Block::Transforms(Transforms { model_view, texture, ..Default::default() }));
    let smooth = Sampling { smooth_when_small: true, smooth_when_large: true, ..Default::default() };
    let read = |name, image: &'_ Image| (name, image.view.clone(), image.sampling);
    // The glint alone is the image itself, on the places of what it lies on.
    let alone = matches!(material, Material::ShieldGlint | Material::TrimGlint);
    let main = glint.filter(|_| alone).unwrap_or(image);
    let mut given = vec![
        ("Sampler0", main.view.clone(), material.sampling().unwrap_or(main.sampling)),
        ("Sampler1", images.overlay.clone(), smooth),
        ("Sampler2", lightmap.clone(), smooth),
    ];
    given.extend(glint.map(|glint| read("GlintSampler", glint)));
    given.extend(mask.map(|mask| read("DissolveMaskSampler", mask)));
    let given: Vec<_> =
        given.iter().map(|(name, view, sampling)| Texture { name, view, sampling: *sampling }).collect();
    let order = if material.sorted() { far_to_near(vertices, view.flat) } else { Vec::new() };
    let vertices = if order.is_empty() { Vertices::World(vertices) } else { Vertices::Sorted(vertices, &order) };
    packs.draws.push((material.family(), layer), &pipeline, &given, view.scissor, vertices);
}

#[cfg(test)]
thread_local! {
    /// Where ours are known to differ: the faces that blend are not sorted, a block on its way has no smaller images.
    pub(crate) static LIKE_OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Ranks of the faces from the farthest to the nearest, by the middle of two opposite corners; at the same distance,
/// as they come. `flat`: by their height over the screen.
pub(super) fn far_to_near(vertices: &[Vertex], flat: bool) -> Vec<u32> {
    let distance = |face: &[Vertex; 4]| {
        let middle = (Vec3::from(face[0].position) + Vec3::from(face[2].position)) / 2.0;
        if flat { -middle.z } else { middle.length_squared() }
    };
    let distances: Vec<f32> = vertices.as_chunks().0.iter().map(distance).collect();
    let mut order: Vec<u32> = (0..distances.len() as u32).collect();
    #[cfg(test)]
    if LIKE_OURS.get() {
        return order;
    }
    order.sort_by(|a, b| distances[*b as usize].total_cmp(&distances[*a as usize]));
    order
}

/// What reads an image that the game does not always read from the same place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Reader {
    /// Shares its images with the shulkers, but reads them in an atlas.
    ShulkerBox,
    /// The book of the enchanting screen: the file, where the books of the world read an atlas.
    ScreenBook,
    Other,
}

/// Atlas of the game that holds the image `name` of our sheet for `reader`, and its name there; `None`: a file of its
/// own.
pub(crate) fn sprite_of(name: &str, reader: Reader) -> Option<(&'static str, String)> {
    match name {
        "#fire_0" => return Some(("minecraft:blocks", "minecraft:block/fire_0".into())),
        "#fire_1" => return Some(("minecraft:blocks", "minecraft:block/fire_1".into())),
        _ => {}
    }
    if let Some(model) = name.strip_prefix("#tex/") {
        return Some(("minecraft:blocks", model.to_owned()));
    }
    let named = |namespace: &str, path: &str| format!("{namespace}:{path}");
    if let Some(painting) = name.strip_prefix("painting/") {
        let sprite = if painting.contains(':') { painting.to_owned() } else { named("minecraft", painting) };
        return Some(("minecraft:paintings", sprite));
    }
    let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let atlas = match path.strip_prefix("entity/")?.split_once('/')? {
        ("chest", _) => "minecraft:chests",
        ("shulker", _) if reader == Reader::ShulkerBox => "minecraft:shulker_boxes",
        ("banner", _) => "minecraft:banner_patterns",
        ("shield", _) => "minecraft:shield_patterns",
        ("decorated_pot", _) => "minecraft:decorated_pot",
        ("enchantment", "enchanting_table_book") if reader == Reader::ScreenBook => return None,
        ("conduit", _) | ("bell", "bell_body") | ("enchantment", "enchanting_table_book") => "minecraft:blocks",
        _ => return None,
    };
    Some((atlas, named(namespace, path)))
}

/// Image `sprite` of the models of the items and the blocks: the game looks for it among the items, then among the blocks,
/// whose missing image stands in for the others, even when a model names it. `None`: it cannot be told without the two
/// atlases.
pub(crate) fn sprite_of_model(atlases: &Atlases, sprite: &str) -> Option<Image> {
    let (items, blocks) = (atlases.get("minecraft:items")?, atlases.get("minecraft:blocks")?);
    let of_items = sprite != rc_assets::atlas::MISSING && items.0.sprites.contains_key(sprite);
    let (atlas, view) = if of_items { items } else { blocks };
    let place = atlas.uv(atlas.sprite(sprite));
    Some(Image { view: view.clone(), sampling: Sampling::default(), place })
}

/// File of the image `name` of our sheet, for what its `.mcmeta` says; `None`: it has none.
pub(crate) fn file_of(name: &str) -> Option<String> {
    let (namespace, path) = match name {
        "#glint" => ("minecraft", "misc/enchanted_glint_item".to_owned()),
        "#glint_armor" => ("minecraft", "misc/enchanted_glint_armor".to_owned()),
        _ if name.starts_with('#') || name.starts_with("rustcraft:") => return None,
        _ => match (name.strip_prefix("entity/equipment/"), name.split_once(':')) {
            (Some(worn), Some(_)) => {
                let (kind, texture) = worn.split_once('/')?;
                let (namespace, path) = texture.split_once(':')?;
                (namespace, format!("entity/equipment/{kind}/{path}"))
            }
            (None, Some((namespace, path))) => (namespace, path.to_owned()),
            _ => ("minecraft", name.to_owned()),
        },
    };
    Some(format!("assets/{namespace}/textures/{path}.png"))
}

/// How an image with a file of its own is read: repeated, texel by texel, unless `meta` (its `.mcmeta`) says otherwise.
pub(crate) fn sampling_of(meta: Option<&[u8]>) -> Sampling {
    let meta: Option<serde_json::Value> = meta.and_then(|bytes| serde_json::from_slice(bytes).ok());
    let says = |what| meta.as_ref().is_some_and(|m| m["texture"][what].as_bool() == Some(true));
    let smooth = says("blur");
    Sampling { repeat: !says("clamp"), smooth_when_small: smooth, smooth_when_large: smooth, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A banner seen from behind and one seen from the front do not blend in the same order; the numbers of the corners
    /// do not change for all that.
    #[test]
    fn faces_that_blend_are_drawn_from_the_farthest() {
        let at = |x: f32, z: f32| Vertex { position: [x, 0.0, z], ..Default::default() };
        let face = |z: f32| [at(-1.0, z), at(-1.0, z), at(1.0, z), at(1.0, z)];
        let faces = [face(-2.0), face(-5.0), face(-2.0), face(3.0)].concat();
        assert_eq!(far_to_near(&faces, false), [1, 3, 0, 2]);
        assert_eq!(far_to_near(&faces, true), [1, 0, 2, 3]);
    }

    #[test]
    fn images_are_read_where_the_game_keeps_them() {
        let sprite = |name, reader| sprite_of(name, reader).map(|(atlas, sprite)| format!("{atlas} {sprite}"));
        for (name, expected) in [
            ("entity/chest/normal", Some("minecraft:chests minecraft:entity/chest/normal")),
            ("mine:entity/chest/x", Some("minecraft:chests mine:entity/chest/x")),
            ("painting/kebab", Some("minecraft:paintings minecraft:kebab")),
            ("painting/mine:x", Some("minecraft:paintings mine:x")),
            ("entity/bell/bell_body", Some("minecraft:blocks minecraft:entity/bell/bell_body")),
            ("#fire_1", Some("minecraft:blocks minecraft:block/fire_1")),
            ("entity/zombie/zombie", None),
            ("entity/shulker/shulker_red", None),
            ("#skin", None),
        ] {
            assert_eq!(sprite(name, Reader::Other).as_deref(), expected, "{name}");
        }
        let boxed = sprite("entity/shulker/shulker_red", Reader::ShulkerBox);
        assert_eq!(boxed.as_deref(), Some("minecraft:shulker_boxes minecraft:entity/shulker/shulker_red"));
        let book = "entity/enchantment/enchanting_table_book";
        let in_the_world = sprite(book, Reader::Other);
        assert_eq!(
            in_the_world.as_deref(),
            Some("minecraft:blocks minecraft:entity/enchantment/enchanting_table_book")
        );
        assert_eq!(sprite(book, Reader::ScreenBook), None);

        for (name, expected) in [
            ("entity/zombie/zombie", Some("assets/minecraft/textures/entity/zombie/zombie.png")),
            ("entity/equipment/humanoid/mine:x", Some("assets/mine/textures/entity/equipment/humanoid/x.png")),
            ("#glint", Some("assets/minecraft/textures/misc/enchanted_glint_item.png")),
            ("#trim:x@y", None),
        ] {
            assert_eq!(file_of(name).as_deref(), expected, "{name}");
        }
        let smooth = Sampling { smooth_when_small: true, smooth_when_large: true, ..Default::default() };
        assert_eq!(sampling_of(Some(br#"{"texture": {"blur": true, "clamp": true}}"#)), smooth);
        assert_eq!(sampling_of(None), Sampling { repeat: true, ..Default::default() });
    }

    /// Only what is drawn like the terrain is: an item has no smaller images, even one of a block.
    #[test]
    fn blocks_on_their_way_have_smaller_images() {
        let smaller = Sampling { smooth_when_small: true, mipmaps: true, ..Default::default() };
        for block in [Material::Block, Material::BlockCutout, Material::BlockTranslucent] {
            assert_eq!(block.sampling(), Some(smaller), "{block:?}");
        }
        for other in [Material::Item, Material::ItemTranslucent, Material::Cutout] {
            assert_eq!(other.sampling(), None, "{other:?}");
        }
    }

    /// By hand: 10 degrees, scale, then the move.
    #[test]
    fn the_glint_moves_and_turns_like_in_the_game() {
        let at = glint_matrix([0.25, 0.75], 0.5).transform_point3(Vec3::new(1.0, 0.0, 0.0));
        assert!((at - Vec3::new(0.492_403_9 - 0.25, 0.086_824_09 + 0.75, 0.0)).length() < 1e-6, "{at}");
    }

    #[test]
    fn overlay_of_the_game() {
        assert_eq!(overlay_texel(3, 7), [255, 0, 0, 178]);
        assert_eq!((overlay_texel(0, 10), overlay_texel(15, 10)), ([255; 4], [255, 255, 255, 63]));
    }
}
