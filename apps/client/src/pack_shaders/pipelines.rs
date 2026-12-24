//! Families of drawings that the shaders of packs take over. A family is drawn whole by the programs of the game, those
//! the packs replace and the others, or whole by ours: one order of drawing. Nothing exists here for packs that touch
//! none of the families in [`DRAWN`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use rc_data::shader_table::{BlendEquation, BlendFactor, BlendOp, Compare, Component, Format, Pipeline, ShaderTable};
use rc_pack_shaders::{
    Atlas, AtlasSettings, Content, Orientation, Replaced, Slot, SlotKind, Sources, Stage, Translated,
};

use super::PackShaderSources;
use super::atlas::{self, Atlases};
use super::draws::{Draws, Layer, Texture, Vertices};
use super::fx::Made;
use super::images::Images;
use super::post_chain::{Compiler, guarded};
use super::sky::LightImage;
use super::uniforms::FrameValues;
use super::vertices::{Layout, Order};

/// Drawings that go together: all of them by the shaders of the game, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Family {
    /// Screens and what stands over the world, but for their text.
    Interface,
    /// Text of the screens.
    InterfaceText,
    /// Fire, water and blocks over the eyes.
    ScreenEffects,
    Panorama,
    /// Dome, sun, moon, stars, sunrise, sky of the End.
    Sky,
    Clouds,
    /// Rain and snow.
    Weather,
    WorldBorder,
    /// Outlines and traces.
    Lines,
    /// Faces and points of the debug displays.
    Debug,
    /// Bolts and rays.
    Lightning,
    Leash,
    Beams,
    Portals,
    Cracks,
    Particles,
    /// Names, signs, text displays.
    WorldText,
    Entities,
    /// Items and blocks that are not part of the terrain.
    Items,
    Terrain,
    /// The image of the light levels.
    Light,
}

impl Family {
    /// Drawn among the terrain: what the fog hides of the terrain may be seen through it.
    fn is_in_the_world(self) -> bool {
        use Family::{Interface, InterfaceText, Light, Panorama, ScreenEffects};
        !matches!(self, Interface | InterfaceText | ScreenEffects | Panorama | Light)
    }
}

/// Families that the frame draws from [`PackShaders`]. Whoever adds one adds its programs to those of `warning.rs`.
pub(crate) const DRAWN: &[Family] = &[
    Family::Sky,
    Family::Clouds,
    Family::WorldBorder,
    Family::Entities,
    Family::Lines,
    Family::Debug,
    Family::Lightning,
    Family::Leash,
    Family::Beams,
    Family::Portals,
    Family::Cracks,
    Family::Particles,
    Family::Weather,
    Family::Light,
    Family::Interface,
    Family::InterfaceText,
    Family::WorldText,
    Family::Items,
    Family::Panorama,
];

/// Family of a pipeline of the game; `None`: whole-screen passes, which belong to no family.
pub(super) fn family(pipeline: &Pipeline) -> Option<Family> {
    let name = short(pipeline);
    let on_screen = || pipeline.defines.iter().any(|(name, _)| name == "IS_GUI");
    let [vertex, fragment] =
        [&pipeline.vertex, &pipeline.fragment].map(|p| p.strip_prefix("minecraft:core/").unwrap_or_default());
    Some(match (vertex, fragment) {
        ("position_tex_color", _) => match name {
            "end_sky" => Family::Sky,
            "block_screen_effect" | "fire_screen_effect" => Family::ScreenEffects,
            _ => Family::Interface,
        },
        ("position_color", _) if name == "sunrise_sunset" => Family::Sky,
        ("position_color" | "debug_point", _) => Family::Debug,
        ("particle", _) if name.ends_with("weather") => Family::Weather,
        ("particle", _) => Family::Particles,
        ("text", _) if on_screen() => Family::InterfaceText,
        ("text", _) => Family::WorldText,
        ("gui", _) => Family::Interface,
        ("panorama", _) => Family::Panorama,
        ("sky" | "stars" | "position_tex", _) => Family::Sky,
        ("clouds", _) => Family::Clouds,
        ("world_border", _) => Family::WorldBorder,
        ("rendertype_lines", _) => Family::Lines,
        ("rendertype_lightning", _) => Family::Lightning,
        ("rendertype_leash", _) => Family::Leash,
        ("rendertype_beacon_beam", _) => Family::Beams,
        ("rendertype_end_portal", _) => Family::Portals,
        ("rendertype_crumbling", _) => Family::Cracks,
        ("entity" | "glint" | "rendertype_entity_shadow" | "rendertype_outline" | "rendertype_water_mask", _) => {
            Family::Entities
        }
        ("item" | "block", _) => Family::Items,
        ("terrain", _) | (_, "oit_composite" | "oit_depth_bounds_cull") => Family::Terrain,
        (_, "lightmap") => Family::Light,
        _ => return None,
    })
}

/// Draws a stage of improved transparency, which gathers what is translucent before it is laid over the frame.
pub(super) fn is_stage(pipeline: &Pipeline) -> bool {
    pipeline.defines.iter().any(|(name, _)| name == "OIT")
}

/// Last part of its name: `minecraft:pipeline/gui` is `gui`.
fn short(pipeline: &Pipeline) -> &str {
    pipeline.name.rsplit('/').next().unwrap_or_default()
}

/// Images that a pipeline reads and that the frame has drawn: like its own, their first row is the one at the top.
/// `None`: everything is laid out like in the game, first row at the bottom.
fn drawn_images(pipeline: &Pipeline) -> Option<&'static [&'static str]> {
    const TRANSPARENCY: &[&str] = &["Coeff0", "Coeff1", "Coeff2", "Coeff3", "DepthBoundsSampler", "InSampler"];
    match pipeline.fragment.as_str() {
        // Icons of the items and models of the screens.
        _ if short(pipeline) == "gui_textured_premultiplied_alpha" => Some(&["Sampler0"]),
        "minecraft:core/lightmap" => None,
        // The light it gathered, under the name that the others give to a texture of the packs.
        "minecraft:core/oit_composite" => Some(&["Coeff0", "Coeff1", "Coeff2", "Coeff3", "Sampler0"]),
        _ => Some(TRANSPARENCY),
    }
}

/// The families that the packs replace, on the card, and what the frame draws with them.
pub(crate) struct PackShaders {
    /// All those made. What a frame draws: [`PackShaders::family`].
    pub families: BTreeMap<Family, FamilyPipelines>,
    pub draws: Draws,
    /// Atlases that these families read, if one does.
    pub atlases: Option<Atlases>,
    /// The other images that they read: see [`PackShaders::load_images`].
    pub images: Images,
    /// With the family of the light only.
    pub(super) light: Option<LightImage>,
    pub(super) made: Made,
    /// Those that improved transparency draws in stages. The frame does not do it their way: they are wholly ours while
    /// the option is on.
    staged: BTreeSet<Family>,
    /// Programs of the packs for them.
    pub of_staged: BTreeSet<String>,
    /// Of the frame.
    improved_transparency: bool,
    values: FrameValues,
    /// Colours of the light levels, and their view.
    light_seen: Option<(wgpu::Texture, wgpu::TextureView)>,
}

/// Pipelines of a family, by the last part of their name.
pub(crate) type FamilyPipelines = BTreeMap<String, Arc<PackPipeline>>;

impl PackShaders {
    /// `None`: the packs replace nothing of `drawn`, or nothing can be drawn with them. Then the programs of the packs
    /// that this card does not draw with, for the player to be told: those the game's own stand in for, and all those of
    /// a family left to ours. `frame`: format of the image of the frame.
    pub fn new(
        device: &wgpu::Device,
        shaders: &PackShaderSources,
        frame: wgpu::TextureFormat,
        drawn: &[Family],
    ) -> (Option<PackShaders>, BTreeSet<String>) {
        let nothing = (None, BTreeSet::new());
        if shaders.unjudged.is_some() || drawn.is_empty() {
            return nothing;
        }
        let t = Instant::now();
        let Some(table) = table() else { return nothing };
        let replaced = replaced(&table, &shaders.replaced, drawn);
        if replaced.is_empty() {
            return nothing;
        }
        let Some(compiler) = Compiler::open() else {
            return (None, of_packs(&shaders.replaced, replaced.values().flatten().flat_map(|p| programs(p))));
        };
        let dx12 = device.adapter_info().backend == wgpu::Backend::Dx12;
        let make = |pipelines: &[&Pipeline], sources: &Sources| {
            let modules = translated(&compiler, pipelines, sources, dx12);
            let one = |(pipeline, module): (&&Pipeline, Result<Translated, String>)| {
                PackPipeline::new(device, pipeline, &module?, frame).map(Arc::new)
            };
            pipelines.par_iter().zip(modules).map(one).collect()
        };
        let (mut families, mut fallen) = (BTreeMap::new(), BTreeSet::new());
        let (mut staged, mut of_staged) = (BTreeSet::new(), BTreeSet::new());
        for (family, mut pipelines) in replaced {
            let all = pipelines.clone();
            pipelines.retain(|pipeline| within_reach(device.features(), pipeline));
            match whole(&pipelines, &shaders.replaced.sources, || compiler.game(), make) {
                Ok((made, spoiled)) => {
                    families.insert(family, made);
                    fallen.extend(spoiled);
                    if all.iter().any(|pipeline| is_stage(pipeline)) {
                        staged.insert(family);
                        of_staged.extend(all.iter().flat_map(|pipeline| programs(pipeline)));
                    }
                }
                Err(why) => {
                    eprintln!("shaders of packs: {family:?} drawn our way: {why}");
                    fallen.extend(all.iter().flat_map(|pipeline| programs(pipeline)));
                }
            }
        }
        let count: usize = families.values().map(BTreeMap::len).sum();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!("shaders of packs: {count} pipelines for {:?} in {ms:.0} ms", families.keys().collect::<Vec<_>>());
        let blocks = families.values().flat_map(BTreeMap::values).flat_map(|pipeline| pipeline.blocks());
        let draws = Draws::new(device, blocks);
        let of_staged = of_packs(&shaders.replaced, of_staged);
        let packs = PackShaders {
            families,
            draws,
            atlases: None,
            images: Images::default(),
            light: None,
            made: Made::default(),
            staged,
            of_staged,
            improved_transparency: false,
            values: FrameValues::default(),
            light_seen: None,
        };
        let packs = (!packs.families.is_empty()).then_some(packs);
        (packs, of_packs(&shaders.replaced, fallen))
    }

    /// Puts on the card the atlases that the families read, among those of `read`, made with `settings`. The families that
    /// need one that cannot be made are left to ours: gives their programs, among those that `packs` replace.
    pub fn load_atlases(
        &mut self,
        gpu: (&wgpu::Device, &wgpu::Queue),
        packs: &Replaced,
        mut read: BTreeMap<&'static str, Atlas>,
        settings: AtlasSettings,
    ) -> BTreeSet<String> {
        let names: BTreeSet<&str> = self.families.keys().flat_map(|family| atlas::read_by(*family)).copied().collect();
        if names.is_empty() {
            return BTreeSet::new();
        }
        let t = Instant::now();
        read.retain(|name, _| names.contains(name));
        let made = if read.len() < names.len() {
            Err("not all of their atlases were read".into())
        } else {
            Atlases::new(gpu, &packs.sources, read, settings)
        };
        match made {
            Ok(atlases) => {
                let ms = t.elapsed().as_secs_f64() * 1e3;
                eprintln!("shaders of packs: {} atlases in {ms:.0} ms", names.len());
                self.atlases = Some(atlases);
                BTreeSet::new()
            }
            Err(why) => {
                let without: Vec<Family> =
                    self.families.keys().copied().filter(|family| !atlas::read_by(*family).is_empty()).collect();
                eprintln!("shaders of packs: {without:?} drawn our way: {why}");
                self.families.retain(|family, _| !without.contains(family));
                without.iter().flat_map(|family| replaced_in(packs, *family)).collect()
            }
        }
    }

    /// Makes the other images that the families read, once those that lack an atlas are gone.
    pub fn load_images(&mut self, card: (&wgpu::Device, &wgpu::Queue), assets: &rc_assets::Assets) {
        for family in self.families.keys() {
            self.images.add(*family, card, assets);
        }
        if self.families.contains_key(&Family::Light) {
            self.light = Some(LightImage::new(card.0, card.1));
        }
    }

    /// Starts a frame: nothing is recorded yet.
    pub fn begin(&mut self, values: &FrameValues, improved_transparency: bool) {
        (self.improved_transparency, self.values) = (improved_transparency, *values);
        self.draws.begin(values);
    }

    /// View of the colours of the light levels: the same from one frame to the next, the bindings are kept by it.
    pub fn light_view(&mut self, lightmap: &wgpu::Texture) -> wgpu::TextureView {
        if self.light_seen.as_ref().is_none_or(|(known, _)| known != lightmap) {
            self.light_seen = None;
        }
        self.light_seen.get_or_insert_with(|| (lightmap.clone(), lightmap.create_view(&Default::default()))).1.clone()
    }

    /// See [`Atlases::tick`]; with the values of the last frame.
    pub fn tick(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if let Some(atlases) = &mut self.atlases {
            atlases.tick(device, queue, &self.values);
        }
    }

    /// Something of the world is drawn with them, whose programs do with the fog what they want.
    pub fn draw_the_world(&self) -> bool {
        self.families.keys().any(|family| family.is_in_the_world() && self.family(*family).is_some())
    }

    /// Something is drawn with them on the image of the frame, whose depths they read; the light has its own image.
    pub fn draw_on_the_frame(&self) -> bool {
        self.families.keys().any(|family| *family != Family::Light && self.family(*family).is_some())
    }

    /// What it takes to record what a frame draws of `family`; `None`: see [`PackShaders::family`].
    pub(super) fn pencils(&mut self, family: Family) -> Option<Pencils<'_>> {
        let ours = self.improved_transparency && self.staged.contains(&family);
        let pipelines = self.families.get(&family).filter(|_| !ours)?;
        Some(Pencils { pipelines, draws: &mut self.draws, images: &self.images, atlases: self.atlases.as_ref() })
    }

    /// `None`: drawn our way in this frame, and not to be recorded.
    pub fn family(&self, family: Family) -> Option<&FamilyPipelines> {
        self.families.get(&family).filter(|_| self.will_draw(family, self.improved_transparency))
    }

    /// `family` is drawn with them in a frame with or without improved transparency: known before [`PackShaders::begin`].
    pub fn will_draw(&self, family: Family, improved_transparency: bool) -> bool {
        self.families.contains_key(&family) && !(improved_transparency && self.staged.contains(&family))
    }
}

/// What records the draws of a family.
pub(super) struct Pencils<'a> {
    pub pipelines: &'a FamilyPipelines,
    pub draws: &'a mut Draws,
    pub images: &'a Images,
    pub atlases: Option<&'a Atlases>,
}

impl Pencils<'_> {
    /// Adds a draw; nothing for a pipeline that this card does without.
    pub fn draw(&mut self, at: (Family, Layer), pipeline: &str, textures: &[Texture<'_>], vertices: Vertices<'_>) {
        if let Some(pipeline) = self.pipelines.get(pipeline) {
            self.draws.push(at, pipeline, textures, None, vertices);
        }
    }
}

pub(super) fn table() -> Option<ShaderTable> {
    rc_data::shader_table("26.3").map(complete).map_err(|e| eprintln!("shaders of packs: {e}")).ok()
}

/// Adds the pipelines of the items that the table lacks. The game gives the same name to two or three of them and only
/// knows the last by it: the one with the glint of the compasses. It makes the others when an item asks for them, after
/// the packs were judged: the table stays as it is for that. Ours get a name each.
pub(super) fn complete(mut table: ShaderTable) -> ShaderTable {
    let find = |name: &str| table.pipelines.iter().find(|p| short(p) == name).cloned();
    let (Some(plain), Some(cutout), Some(translucent)) =
        (find("item_translucent"), find("item_cutout"), find("item_translucent_glint"))
    else {
        return table;
    };
    let special = |p: &Pipeline| p.defines.iter().any(|(name, _)| name == "GLINT_SPECIAL");
    if special(&plain) || !special(&cutout) || !special(&translucent) {
        return table;
    }
    let named = |p: Pipeline, name: &str| Pipeline { name: format!("minecraft:pipeline/{name}"), ..p };
    // The same glint for all the places of the item: no second place in the vertices.
    let everywhere = |p: &Pipeline| {
        let mut p = Pipeline { vertex_buffers: plain.vertex_buffers.clone(), ..p.clone() };
        p.defines.retain(|(name, _)| name != "GLINT_SPECIAL");
        p
    };
    let made = [
        named(Pipeline { targets: cutout.targets.clone(), ..plain.clone() }, "item_cutout"),
        named(everywhere(&cutout), "item_cutout_glint"),
        named(everywhere(&translucent), "item_translucent_glint"),
        named(cutout.clone(), "item_cutout_glint_special"),
        named(translucent.clone(), "item_translucent_glint_special"),
    ];
    table.pipelines.retain(|p| !matches!(short(p), "item_cutout" | "item_translucent_glint"));
    table.pipelines.extend(made);
    table
}

/// Families of `drawn` with a program that the packs replace, and all their pipelines.
fn replaced<'a>(table: &'a ShaderTable, packs: &Replaced, drawn: &[Family]) -> BTreeMap<Family, Vec<&'a Pipeline>> {
    let mut families: BTreeMap<Family, Vec<&Pipeline>> = BTreeMap::new();
    for pipeline in &table.pipelines {
        if let Some(family) = family(pipeline).filter(|family| drawn.contains(family)) {
            families.entry(family).or_default().push(pipeline);
        }
    }
    let of_packs = |id: &str, stage| packs.programs.iter().any(|p| p.id == id && p.stage == stage);
    let touched = |p: &&Pipeline| of_packs(&p.vertex, Stage::Vertex) || of_packs(&p.fragment, Stage::Fragment);
    families.retain(|_, pipelines| pipelines.iter().any(touched));
    families
}

/// Programs of the packs for the families in `drawn` that cannot be translated: the game's own are drawn instead.
/// Compiles them all: not for the thread that draws, which finds them compiled afterwards. What only a card can tell is in
/// the answer of [`PackShaders::new`].
pub(super) fn left_out(packs: &Replaced, drawn: &[Family]) -> BTreeSet<String> {
    let Some(table) = (!drawn.is_empty()).then(table).flatten() else { return BTreeSet::new() };
    let families = replaced(&table, packs, drawn);
    let Some(compiler) = (!families.is_empty()).then(Compiler::open).flatten() else { return BTreeSet::new() };
    let make = |pipelines: &[&Pipeline], sources: &Sources| translated(&compiler, pipelines, sources, false);
    let fallen = families.values().flat_map(|pipelines| {
        let whole = whole(pipelines, &packs.sources, || compiler.game(), make);
        whole.map_or_else(|_| pipelines.iter().flat_map(|p| programs(p)).collect(), |(_, fallen)| fallen)
    });
    of_packs(packs, fallen)
}

/// Programs of the packs for `family`; none: it stays ours.
pub(super) fn replaced_in(packs: &Replaced, family: Family) -> BTreeSet<String> {
    let Some(table) = table() else { return BTreeSet::new() };
    let families = replaced(&table, packs, &[family]);
    of_packs(packs, families.values().flatten().flat_map(|pipeline| programs(pipeline)))
}

/// Those of `programs` that the packs replace.
fn of_packs<'a>(packs: &Replaced, programs: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    programs.into_iter().filter(|id| packs.programs.iter().any(|p| p.id == *id)).map(str::to_owned).collect()
}

fn programs(pipeline: &Pipeline) -> [&str; 2] {
    [&pipeline.vertex, &pipeline.fragment]
}

/// What `make` gives for each of `pipelines`, all from the same family, by the last part of their names; an optional one
/// may be missing, like in the game. Two programs that work together and that `packs` spoils are taken from `game`
/// instead, for all their pipelines, and are listed. `Err`: not even then.
pub(super) fn whole<'p, 'g, T>(
    pipelines: &[&'p Pipeline],
    packs: &Sources,
    game: impl FnOnce() -> &'g Sources,
    make: impl Fn(&[&Pipeline], &Sources) -> Vec<Result<T, String>>,
) -> Result<(BTreeMap<String, T>, BTreeSet<&'p str>), String> {
    let mut made: Vec<Result<T, String>> = make(pipelines, packs);
    let mut fallen = BTreeSet::new();
    for (pipeline, made) in pipelines.iter().zip(&made) {
        if let (true, Err(why)) = (pipeline.required, made)
            && fallen.insert(programs(pipeline))
        {
            eprintln!("shaders of packs: {} drawn with the game's own: {why}", pipeline.name);
        }
    }
    if !fallen.is_empty() {
        let again: Vec<usize> = (0..pipelines.len()).filter(|i| fallen.contains(&programs(pipelines[*i]))).collect();
        let from_the_game = make(&again.iter().map(|i| pipelines[*i]).collect::<Vec<_>>(), game());
        for (i, one) in again.into_iter().zip(from_the_game) {
            made[i] = one;
        }
    }
    let mut whole = BTreeMap::new();
    for (pipeline, made) in pipelines.iter().zip(made) {
        match made {
            Ok(made) => _ = whole.insert(short(pipeline).to_owned(), made),
            Err(why) if pipeline.required => return Err(format!("{}: {why}", pipeline.name)),
            Err(_) => {}
        }
    }
    Ok((whole, fallen.into_iter().flatten().collect()))
}

fn translated(
    compiler: &Compiler,
    pipelines: &[&Pipeline],
    sources: &Sources,
    dx12: bool,
) -> Vec<Result<Translated, String>> {
    let mut alike: BTreeMap<Option<&[&str]>, Vec<usize>> = BTreeMap::new();
    for (i, pipeline) in pipelines.iter().enumerate() {
        alike.entry(drawn_images(pipeline)).or_default().push(i);
    }
    let mut answers: BTreeMap<usize, Result<Translated, String>> = BTreeMap::new();
    for (images, ranks) in alike {
        let some: Vec<&Pipeline> = ranks.iter().map(|i| pipelines[*i]).collect();
        let orientation = images.map_or(Orientation::Game, |images| Orientation::Screen { images });
        for (i, answer) in ranks.into_iter().zip(compiler.judge.translate(&some, sources, orientation, dx12)) {
            let unknown = |t: &Translated| t.slots.iter().find_map(|slot| binding(pipelines[i], slot).err());
            answers.insert(i, answer.and_then(|t| unknown(&t).map_or(Ok(t), Err)));
        }
    }
    answers.into_values().collect()
}

/// A card without these features does without the wireframe, and without the improved transparency.
fn within_reach(features: wgpu::Features, pipeline: &Pipeline) -> bool {
    let blends_floats = pipeline.targets.iter().flatten().any(|target| {
        target.blend.is_some() && target.write_mask != 0 && target.format.component == Component::Float32
    });
    (!pipeline.wireframe || features.contains(wgpu::Features::POLYGON_MODE_LINE))
        && (!blends_floats || features.contains(wgpu::Features::FLOAT32_BLENDABLE))
}

/// A pipeline of the game on the card.
#[derive(Debug)]
pub(crate) struct PackPipeline {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) layout: wgpu::BindGroupLayout,
    /// What it reads, by binding.
    pub(super) given: Vec<(u32, Given)>,
    pub(super) vertices: Layout,
    pub(super) order: Order,
}

/// What a pipeline reads at a binding, under its name in the programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Given {
    /// By a dynamic offset; empty name: [`super::uniforms::Block::TargetHeight`].
    Block {
        name: String,
        size: u32,
    },
    Image(String),
    /// Of the image of this name.
    Sampler(String),
}

impl PackPipeline {
    /// `Err`: this card cannot draw with it, or it reads something else than what the game gives.
    fn new(
        device: &wgpu::Device,
        pipeline: &Pipeline,
        translated: &Translated,
        frame: wgpu::TextureFormat,
    ) -> Result<PackPipeline, String> {
        let bytes = device.limits().max_uniform_buffer_binding_size;
        let (mut entries, mut given) = (Vec::new(), Vec::new());
        for slot in &translated.slots {
            let (ty, what) = binding(pipeline, slot)?;
            if let Given::Block { name, size } = &what
                && u64::from(*size) > bytes
            {
                return Err(format!("{name}: {size} bytes"));
            }
            entries.push(entry(slot, ty));
            given.push((slot.binding, what));
        }
        let (vertices, (_, order)) = (Layout::of(pipeline)?, Order::of(pipeline.topology));
        let target = Target {
            // The light levels and the outlines have an image of their own, laid out like the game's.
            color: match pipeline.fragment.as_str() {
                "minecraft:core/lightmap" | "minecraft:core/rendertype_outline" => wgpu::TextureFormat::Rgba8Unorm,
                _ => frame,
            },
            depth: match pipeline.fragment.as_str() {
                "minecraft:core/lightmap" | "minecraft:core/rendertype_outline" => None,
                _ => Some(wgpu::TextureFormat::Depth32Float),
            },
            orientation: drawn_images(pipeline).map_or(Orientation::Game, |images| Orientation::Screen { images }),
        };
        let (layout, pipeline) = guarded(device, || {
            let desc = wgpu::BindGroupLayoutDescriptor { label: Some(&pipeline.name), entries: &entries };
            let layout = device.create_bind_group_layout(&desc);
            let pipeline = render_pipeline(device, pipeline, translated, &layout, &target);
            (layout, pipeline)
        })?;
        Ok(PackPipeline { pipeline: pipeline?, layout, given, vertices, order })
    }

    /// Names of the blocks it reads, and their sizes.
    pub(super) fn blocks(&self) -> impl Iterator<Item = (&str, u32)> {
        self.given.iter().filter_map(|(_, given)| match given {
            Given::Block { name, size } => Some((name.as_str(), *size)),
            _ => None,
        })
    }
}

/// `Err`: not what the game gives under this name. It draws something undefined then; we draw with its own program.
fn binding(pipeline: &Pipeline, slot: &Slot) -> Result<(wgpu::BindingType, Given), String> {
    let name = slot.resource.map_or("", |i| pipeline.resources[i].name.as_str());
    let block = |size: u32| {
        let ty = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: None,
        };
        (ty, Given::Block { name: name.to_owned(), size: size.next_multiple_of(16) })
    };
    let image = |cube: bool, sample_type| {
        let view_dimension = if cube { wgpu::TextureViewDimension::Cube } else { wgpu::TextureViewDimension::D2 };
        let ty = wgpu::BindingType::Texture { sample_type, view_dimension, multisampled: false };
        (ty, Given::Image(name.to_owned()))
    };
    // Depths and sums of floats: read texel by texel.
    let exact = matches!(name, "DepthBoundsSampler" | "InSampler");
    let six_faces = pipeline.fragment == "minecraft:core/panorama";
    Ok(match slot.kind {
        SlotKind::Block { size } => block(size),
        SlotKind::TargetHeight => block(4),
        SlotKind::Image { cube, content: Content::Float } if cube == six_faces => {
            image(cube, wgpu::TextureSampleType::Float { filterable: !exact })
        }
        SlotKind::Texels(format) => match format.component {
            Component::Sint8 | Component::Sint16 | Component::Sint32 => image(false, wgpu::TextureSampleType::Sint),
            Component::Uint8 | Component::Uint16 | Component::Uint32 => image(false, wgpu::TextureSampleType::Uint),
            _ => image(false, wgpu::TextureSampleType::Float { filterable: false }),
        },
        SlotKind::Sampler { comparison: false } => {
            use wgpu::SamplerBindingType::{Filtering, NonFiltering};
            let ty = wgpu::BindingType::Sampler(if exact { NonFiltering } else { Filtering });
            (ty, Given::Sampler(name.to_owned()))
        }
        kind => return Err(format!("{name}: read as {kind:?}")),
    })
}

pub(super) fn entry(slot: &Slot, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    let mut visibility = wgpu::ShaderStages::empty();
    visibility.set(wgpu::ShaderStages::VERTEX, slot.in_vertex);
    visibility.set(wgpu::ShaderStages::FRAGMENT, slot.in_fragment);
    wgpu::BindGroupLayoutEntry { binding: slot.binding, visibility, ty, count: None }
}

/// What a pipeline draws into.
pub(super) struct Target<'a> {
    /// Stands for the image of four bytes per pixel of the game.
    pub color: wgpu::TextureFormat,
    pub depth: Option<wgpu::TextureFormat>,
    pub orientation: Orientation<'a>,
}

/// Creates a pipeline with the fixed state of the game; everything it reads is in group 0, laid out as `layout` says. To
/// be called under [`guarded`]. `Err`: a constant of the game that our cards do not have.
pub(super) fn render_pipeline(
    device: &wgpu::Device,
    pipeline: &Pipeline,
    translated: &Translated,
    layout: &wgpu::BindGroupLayout,
    target: &Target<'_>,
) -> Result<wgpu::RenderPipeline, String> {
    let label = Some(pipeline.name.as_str());
    let module = |module: &_| {
        let source = wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(Clone::clone(module)));
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label, source })
    };
    let mut attributes: BTreeMap<u32, Vec<wgpu::VertexAttribute>> = BTreeMap::new();
    for input in &translated.attributes {
        let format = vertex_format(input.format).ok_or_else(|| format!("vertex data {:?}", input.format))?;
        let attribute = wgpu::VertexAttribute { format, offset: input.offset.into(), shader_location: input.location };
        attributes.entry(input.buffer).or_default().push(attribute);
    }
    let buffers: Vec<_> = (0..pipeline.vertex_buffers.iter().map(|b| b.slot + 1).max().unwrap_or(0))
        .map(|slot| {
            let buffer = pipeline.vertex_buffers.iter().find(|b| b.slot == slot)?;
            Some(wgpu::VertexBufferLayout {
                array_stride: buffer.stride.into(),
                step_mode: if buffer.step_rate == 0 {
                    wgpu::VertexStepMode::Vertex
                } else {
                    wgpu::VertexStepMode::Instance
                },
                attributes: attributes.get(&slot).map_or(&[], Vec::as_slice),
            })
        })
        .collect();
    let color = |(location, output): (u32, &Option<rc_data::shader_table::ColorTarget>)| {
        let Some(output) = output else { return Ok(None) };
        let format = match (output.format.component, output.format.count) {
            (Component::Unorm8, 4) => target.color,
            (Component::Float16, 4) => wgpu::TextureFormat::Rgba16Float,
            (Component::Float32, 4) => wgpu::TextureFormat::Rgba32Float,
            _ => return Err(format!("image of {:?}", output.format)),
        };
        let blend = output.blend.map(|blend| {
            Ok::<_, String>(wgpu::BlendState { color: equation(blend.color)?, alpha: equation(blend.alpha)? })
        });
        // An output the program does not write keeps what it held.
        let written = translated.outputs.contains(&location);
        let write_mask = wgpu::ColorWrites::from_bits_truncate(if written { output.write_mask.into() } else { 0 });
        Ok(Some(wgpu::ColorTargetState { format, blend: blend.transpose()?, write_mask }))
    };
    let targets = (0..).zip(&pipeline.targets).map(color).collect::<Result<Vec<_>, String>>()?;
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label,
        bind_group_layouts: &[Some(layout)],
        ..Default::default()
    });
    let clockwise = target.orientation.front_is_clockwise();
    Ok(device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module(&translated.vertex),
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module: &module(&translated.fragment),
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        primitive: wgpu::PrimitiveState {
            topology: Order::of(pipeline.topology).0,
            front_face: if clockwise { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
            cull_mode: pipeline.cull.then_some(wgpu::Face::Back),
            polygon_mode: if pipeline.wireframe { wgpu::PolygonMode::Line } else { wgpu::PolygonMode::Fill },
            ..Default::default()
        },
        // Without a depth of its own, it neither tests nor writes that of the pass.
        depth_stencil: target.depth.map(|format| {
            let depth = pipeline.depth;
            wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(depth.is_some_and(|d| d.write)),
                depth_compare: Some(depth.map_or(wgpu::CompareFunction::Always, |d| compare(d.compare))),
                stencil: Default::default(),
                bias: depth.map_or_else(Default::default, |d| wgpu::DepthBiasState {
                    constant: d.bias_constant as i32,
                    slope_scale: d.bias_slope,
                    clamp: 0.0,
                }),
            }
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    }))
}

fn vertex_format(format: Format) -> Option<wgpu::VertexFormat> {
    use wgpu::VertexFormat as To;
    Some(match (format.component, format.count) {
        (Component::Float32, 1) => To::Float32,
        (Component::Float32, 2) => To::Float32x2,
        (Component::Float32, 3) => To::Float32x3,
        (Component::Float32, 4) => To::Float32x4,
        (Component::Unorm8, 4) => To::Unorm8x4,
        (Component::Snorm8, 4) => To::Snorm8x4,
        (Component::Sint16, 2) => To::Sint16x2,
        (Component::Sint32, 3) => To::Sint32x3,
        _ => return None,
    })
}

fn equation(blend: BlendEquation) -> Result<wgpu::BlendComponent, String> {
    use wgpu::BlendFactor as To;
    let factor = |factor| {
        Ok(match factor {
            BlendFactor::Zero => To::Zero,
            BlendFactor::One => To::One,
            BlendFactor::SrcColor => To::Src,
            BlendFactor::OneMinusSrcColor => To::OneMinusSrc,
            BlendFactor::SrcAlpha => To::SrcAlpha,
            BlendFactor::OneMinusSrcAlpha => To::OneMinusSrcAlpha,
            BlendFactor::SrcAlphaSaturate => To::SrcAlphaSaturated,
            BlendFactor::DstColor => To::Dst,
            BlendFactor::OneMinusDstColor => To::OneMinusDst,
            BlendFactor::DstAlpha => To::DstAlpha,
            BlendFactor::OneMinusDstAlpha => To::OneMinusDstAlpha,
            // The game has no pipeline with them.
            BlendFactor::ConstantColor
            | BlendFactor::OneMinusConstantColor
            | BlendFactor::ConstantAlpha
            | BlendFactor::OneMinusConstantAlpha => return Err(format!("blend by {factor:?}")),
        })
    };
    Ok(wgpu::BlendComponent {
        src_factor: factor(blend.source)?,
        dst_factor: factor(blend.destination)?,
        operation: match blend.op {
            BlendOp::Add => wgpu::BlendOperation::Add,
            BlendOp::Subtract => wgpu::BlendOperation::Subtract,
            BlendOp::ReverseSubtract => wgpu::BlendOperation::ReverseSubtract,
            BlendOp::Min => wgpu::BlendOperation::Min,
            BlendOp::Max => wgpu::BlendOperation::Max,
        },
    })
}

fn compare(compare: Compare) -> wgpu::CompareFunction {
    match compare {
        Compare::Always => wgpu::CompareFunction::Always,
        Compare::Never => wgpu::CompareFunction::Never,
        Compare::Equal => wgpu::CompareFunction::Equal,
        Compare::NotEqual => wgpu::CompareFunction::NotEqual,
        Compare::Less => wgpu::CompareFunction::Less,
        Compare::LessEqual => wgpu::CompareFunction::LessEqual,
        Compare::Greater => wgpu::CompareFunction::Greater,
        Compare::GreaterEqual => wgpu::CompareFunction::GreaterEqual,
    }
}
