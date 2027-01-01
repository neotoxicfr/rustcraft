//! Atlases of two dimensions on the card, for the families of shaders of packs that read one. Like in the game, the
//! sprite programs, which a pack may replace, draw every image there with its margin and on each level; those of the
//! animated images are drawn again as they change.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};

use rayon::prelude::*;
use rc_assets::Assets;
use rc_assets::bake::{AnimationClock, TextureAnimation};
use rc_data::shader_table::{Pipeline, ShaderTable};
use rc_pack_shaders::{
    Atlas, AtlasSettings, Content, Judge, Orientation, Placed, SPRITE_BLOCK, SlotKind, Sources, Translated,
};
use wgpu::util::DeviceExt;

use super::pipelines::{Family, Target, entry, render_pipeline};
use super::post_chain::{Compiler, guarded};
use super::uniforms::{Block, FrameValues};
use crate::options::Options;

/// Sun, moon and flash of the End.
pub(crate) const CELESTIALS: &str = "minecraft:celestials";
pub(crate) const BLOCKS: &str = "minecraft:blocks";
pub(crate) const ITEMS: &str = "minecraft:items";
pub(crate) const PARTICLES: &str = "minecraft:particles";
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// `limit`: longest side of an image on this card. The game also bounds it by what one allocation of the card holds at four
/// bytes per pixel, which gives 16384 on the usual ones: we stop there.
pub(crate) fn settings(options: &Options, limit: u32) -> AtlasSettings {
    let anisotropic = options.i("textureFiltering") == 2;
    AtlasSettings {
        levels: options.i("mipmapLevels").clamp(0, 4) as u32,
        anisotropy: if anisotropic { options.i("maxAnisotropyBit").clamp(1, 3) as u32 } else { 0 },
        max_size: 1 << limit.clamp(1, 16384).ilog2(),
    }
}

/// The atlases that the images of `family` come from.
pub(crate) fn read_by(family: Family) -> &'static [&'static str] {
    match family {
        Family::Entities => &[
            "minecraft:banner_patterns",
            "minecraft:blocks",
            "minecraft:chests",
            "minecraft:decorated_pot",
            // Of the shapes that the outlines go around.
            "minecraft:items",
            "minecraft:paintings",
            "minecraft:shield_patterns",
            "minecraft:shulker_boxes",
        ],
        Family::Interface => &["minecraft:banner_patterns", "minecraft:gui", "minecraft:map_decorations"],
        Family::Items => &[BLOCKS, ITEMS],
        Family::Terrain => &[BLOCKS],
        Family::Particles => &[BLOCKS, ITEMS, PARTICLES],
        // The sprites in a text; those of the other atlases are images of their own.
        Family::InterfaceText | Family::WorldText => &["minecraft:gui"],
        Family::Sky => &[CELESTIALS],
        _ => &[],
    }
}

/// The atlases of the families drawn with the packs, each made once whatever the number of families that read it.
pub(crate) struct Atlases {
    programs: SpritePrograms,
    globals: wgpu::Buffer,
    made: BTreeMap<&'static str, (SpriteAtlas, wgpu::TextureView)>,
    settings: AtlasSettings,
    /// Another one each time they are made again: the images may have moved.
    pub stamp: u32,
}

impl Atlases {
    /// Those of `read`, made with `settings`, by the sprite programs of `sources`. `Err`: this card cannot make them.
    pub fn new(
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        sources: &Sources,
        read: BTreeMap<&'static str, Atlas>,
        settings: AtlasSettings,
    ) -> Result<Atlases, String> {
        let compiler = Compiler::open().ok_or("the compiler of the game is missing")?;
        let table = rc_data::shader_table(rc_data::game::VERSION).map_err(|e| e.to_string())?;
        let globals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("values of the frame for the sprites"),
            contents: &padded(&FrameValues::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let programs = |sources| SpritePrograms::new(device, &compiler.judge, &table, sources, &globals);
        let programs = programs(sources).or_else(|why| {
            eprintln!("atlases for the shaders of packs: drawn with the game's own sprite programs: {why}");
            programs(compiler.game())
        })?;
        let mut atlases = Atlases { programs, globals, made: BTreeMap::new(), settings, stamp: 0 };
        atlases.make((device, queue), read)?;
        Ok(atlases)
    }

    fn make(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        read: BTreeMap<&'static str, Atlas>,
    ) -> Result<(), String> {
        let mut made = BTreeMap::new();
        for (name, places) in read {
            let atlas = SpriteAtlas::new(device, queue, &self.programs, places)?;
            let view = atlas.texture.create_view(&Default::default());
            made.insert(name, (atlas, view));
        }
        // Those of the packs loaded before have other ones too.
        static MADE: AtomicU32 = AtomicU32::new(1);
        (self.made, self.stamp) = (made, MADE.fetch_add(1, Ordering::Relaxed));
        Ok(())
    }

    /// Makes them again if the choices of the player now give others: `true`. `Err`: they are as they were.
    pub fn follow(
        &mut self,
        gpu: (&wgpu::Device, &wgpu::Queue),
        assets: &Assets,
        settings: AtlasSettings,
    ) -> Result<bool, String> {
        let before = std::mem::replace(&mut self.settings, settings);
        if before == settings {
            return Ok(false);
        }
        let names: Vec<_> = self.made.keys().copied().collect();
        self.make(gpu, read(assets, &names, settings)?)?;
        Ok(true)
    }

    /// Exponent of the anisotropic filtering that the player chose; 0: none.
    pub fn anisotropy(&self) -> u8 {
        self.settings.anisotropy as u8
    }

    pub fn get(&self, name: &str) -> Option<(&Atlas, &wgpu::TextureView)> {
        self.made.get(name).map(|(atlas, view)| (&atlas.places, view))
    }

    /// See [`SpriteAtlas::tick`]. `values`: those of the frame.
    pub fn tick(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, values: &FrameValues) {
        let mut animated = self.made.values_mut().filter(|(atlas, _)| atlas.is_animated()).peekable();
        if animated.peek().is_none() {
            return;
        }
        queue.write_buffer(&self.globals, 0, &padded(values));
        let mut encoder = device.create_command_encoder(&Default::default());
        for (atlas, _) in animated {
            atlas.tick(device, &self.programs, &mut encoder);
        }
        queue.submit([encoder.finish()]);
    }

    #[cfg(test)]
    pub(crate) fn names(&self) -> Vec<&'static str> {
        self.made.keys().copied().collect()
    }
}

/// The atlases `names`, ready to go to the card. `Err`: one of them cannot be made, the game fails to load.
pub(crate) fn read(
    assets: &Assets,
    names: &[&'static str],
    settings: AtlasSettings,
) -> Result<BTreeMap<&'static str, Atlas>, String> {
    names.par_iter().map(|name| Ok((*name, Atlas::load(assets, name, settings)?))).collect()
}

fn padded(values: &FrameValues) -> Vec<u8> {
    let mut bytes = Block::Globals(values).bytes();
    bytes.resize(bytes.len().next_multiple_of(16), 0);
    bytes
}

/// The two programs that draw images on the atlases: one image, or a blend of two.
pub(crate) struct SpritePrograms {
    blit: Program,
    interpolate: Program,
    edges: wgpu::Sampler,
}

struct Program {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    given: Vec<(u32, Given)>,
}

/// What a program reads at a binding.
enum Given {
    /// Values of the frame, the same for all.
    Globals(wgpu::Buffer),
    /// [`Atlas::block`], by a dynamic offset.
    Block,
    Image,
    NextImage,
    Sampler,
}

impl SpritePrograms {
    /// Those of `sources`. `globals`: buffer of the values of the frame. `Err`: this card cannot draw with them.
    pub fn new(
        device: &wgpu::Device,
        judge: &Judge,
        table: &ShaderTable,
        sources: &Sources,
        globals: &wgpu::Buffer,
    ) -> Result<SpritePrograms, String> {
        let pipeline = |name: &str| table.pipelines.iter().find(|p| p.name == name).ok_or_else(|| format!("no {name}"));
        let blit = pipeline("minecraft:pipeline/animate_sprite_blit")?;
        let interpolate = pipeline("minecraft:pipeline/animate_sprite_interpolate")?;
        let dx12 = device.adapter_info().backend == wgpu::Backend::Dx12;
        let mut translated = judge.translate(&[blit, interpolate], sources, Orientation::Game, dx12).into_iter();
        let mut program = |pipeline: &Pipeline| {
            let translated = translated.next().unwrap_or_else(|| Err("no answer".into()));
            translated
                .and_then(|t| Program::new(device, pipeline, &t, globals))
                .map_err(|why| format!("{}: {why}", pipeline.name))
        };
        let (blit, interpolate) = (program(blit)?, program(interpolate)?);
        let edges = device.create_sampler(&wgpu::SamplerDescriptor { label: Some("sprite"), ..Default::default() });
        Ok(SpritePrograms { blit, interpolate, edges })
    }
}

impl Program {
    fn new(
        device: &wgpu::Device,
        pipeline: &Pipeline,
        translated: &Translated,
        globals: &wgpu::Buffer,
    ) -> Result<Program, String> {
        let (mut entries, mut given) = (Vec::new(), Vec::new());
        for slot in &translated.slots {
            let name = slot.resource.map_or("", |i| pipeline.resources[i].name.as_str());
            let block = |has_dynamic_offset| wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset,
                min_binding_size: None,
            };
            let (ty, what) = match (name, slot.kind) {
                ("Globals", SlotKind::Block { size }) if u64::from(size) <= globals.size() => {
                    (block(false), Given::Globals(globals.clone()))
                }
                ("SpriteAnimationInfo", SlotKind::Block { size }) if size as usize <= SPRITE_BLOCK => {
                    (block(true), Given::Block)
                }
                (_, SlotKind::Image { cube: false, content: Content::Float }) => {
                    let ty = wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    };
                    (ty, if name == "NextSprite" { Given::NextImage } else { Given::Image })
                }
                (_, SlotKind::Sampler { comparison: false }) => {
                    (wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), Given::Sampler)
                }
                (_, kind) => return Err(format!("{name}: {kind:?}")),
            };
            entries.push(entry(slot, ty));
            given.push((slot.binding, what));
        }
        let label = Some(pipeline.name.as_str());
        let (layout, pipeline) = guarded(device, || {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label, entries: &entries });
            let target = Target { color: FORMAT, depth: None, orientation: Orientation::Game };
            let pipeline = render_pipeline(device, pipeline, translated, &layout, &target);
            (layout, pipeline)
        })?;
        Ok(Program { pipeline: pipeline?, layout, given })
    }
}

/// An atlas on the card. Nothing of it is left once dropped: a reload of the resources makes another one.
pub(crate) struct SpriteAtlas {
    /// Places of the images; the images themselves have gone to the card.
    pub places: Atlas,
    pub texture: wgpu::Texture,
    /// Views to draw on, by level.
    levels: Vec<wgpu::TextureView>,
    /// Blocks of the sprite programs, by sprite in the order of the names, then by level.
    blocks: wgpu::Buffer,
    /// Bytes from one block to the next.
    stride: u32,
    animated: Vec<Animated>,
}

struct Animated {
    /// Rank of the sprite.
    sprite: u32,
    animation: TextureAnimation,
    clock: AnimationClock,
    /// By rank in the file, those that the animation shows.
    frames: BTreeMap<u32, wgpu::TextureView>,
}

/// An image to draw on every level: rank of its sprite, image shown, the next one and its share in thousandths.
struct Draw<'a> {
    sprite: u32,
    image: &'a wgpu::TextureView,
    next: Option<(&'a wgpu::TextureView, u32)>,
}

impl SpriteAtlas {
    /// `Err`: too much for this card.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        programs: &SpritePrograms,
        mut places: Atlas,
    ) -> Result<SpriteAtlas, String> {
        let stride = SPRITE_BLOCK.next_multiple_of(device.limits().min_uniform_buffer_offset_alignment as usize);
        let mut blocks = Vec::new();
        for (sprite, level) in places.sprites.values().flat_map(|s| (0..=places.levels).map(move |level| (s, level))) {
            blocks.extend(places.block(sprite, level));
            blocks.resize(blocks.len().next_multiple_of(stride), 0);
        }
        let atlas = guarded(device, || {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("atlas for the shaders of packs"),
                size: wgpu::Extent3d { width: places.width, height: places.height, depth_or_array_layers: 1 },
                mip_level_count: places.levels + 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let level = |base_mip_level| {
                let one =
                    wgpu::TextureViewDescriptor { base_mip_level, mip_level_count: Some(1), ..Default::default() };
                texture.create_view(&one)
            };
            let levels: Vec<_> = (0..=places.levels).map(level).collect();
            let blocks = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sprites of an atlas"),
                contents: &blocks,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let animated = (0..).zip(places.sprites.values()).filter_map(|(sprite, placed)| {
                let animation = placed.animation.as_ref()?;
                let steps = animation.frames.clone();
                let shown: BTreeMap<u32, _> = steps.iter().map(|(frame, _)| (*frame, (placed, *frame))).collect();
                let views = images(device, queue, &shown.values().copied().collect::<Vec<_>>());
                let animation = TextureAnimation { texture: 0, steps, interpolate: animation.interpolate };
                let frames = shown.into_keys().zip(views).collect();
                Some(Animated { sprite, animation, clock: AnimationClock::default(), frames })
            });
            let animated: Vec<Animated> = animated.collect();
            let still: (Vec<u32>, Vec<_>) = (0..)
                .zip(places.sprites.values())
                .filter(|(_, placed)| placed.animation.is_none())
                .map(|(sprite, placed)| (sprite, (placed, 0)))
                .unzip();
            let views = images(device, queue, &still.1);
            let mut draws: Vec<_> =
                still.0.iter().zip(&views).map(|(sprite, image)| Draw { sprite: *sprite, image, next: None }).collect();
            let mut encoder = device.create_command_encoder(&Default::default());
            draws.extend(animated.iter().map(Animated::draw));
            draw(device, programs, &mut encoder, (&levels, &blocks, stride as u32), &draws);
            queue.submit([encoder.finish()]);
            (texture, levels, blocks, animated)
        });
        let (texture, levels, blocks, animated) = atlas?;
        places.sprites.values_mut().for_each(|sprite| sprite.images = Vec::new());
        Ok(SpriteAtlas { places, texture, levels, blocks, stride: stride as u32, animated })
    }

    /// Something changes with [`SpriteAtlas::tick`].
    pub fn is_animated(&self) -> bool {
        !self.animated.is_empty()
    }

    /// One more tick for the animated images, those that change drawn again. The game does it once for a frame during
    /// which the level runs, however many ticks went by.
    pub fn tick(&mut self, device: &wgpu::Device, programs: &SpritePrograms, encoder: &mut wgpu::CommandEncoder) {
        let mut changed = Vec::new();
        for (rank, animated) in self.animated.iter_mut().enumerate() {
            let before = animated.clock.frame(&animated.animation).0;
            animated.clock.tick(&animated.animation);
            if animated.animation.interpolate || animated.clock.frame(&animated.animation).0 != before {
                changed.push(rank);
            }
        }
        let draws: Vec<_> = changed.into_iter().map(|rank| self.animated[rank].draw()).collect();
        if !draws.is_empty() {
            draw(device, programs, encoder, (&self.levels, &self.blocks, self.stride), &draws);
        }
    }
}

impl Animated {
    fn draw(&self) -> Draw<'_> {
        let (frame, next, share) = self.clock.frame(&self.animation);
        let next = self.animation.interpolate.then(|| (&self.frames[&next], share));
        Draw { sprite: self.sprite, image: &self.frames[&frame], next }
    }
}

/// Draws on every level of an atlas: its views, the blocks of its sprites and the bytes from one to the next.
fn draw(
    device: &wgpu::Device,
    programs: &SpritePrograms,
    encoder: &mut wgpu::CommandEncoder,
    (levels, blocks, stride): (&[wgpu::TextureView], &wgpu::Buffer, u32),
    draws: &[Draw<'_>],
) {
    let bind = |draw: &Draw<'_>| {
        let program = if draw.next.is_some() { &programs.interpolate } else { &programs.blit };
        let entries = program.given.iter().map(|(binding, given)| {
            let resource = match given {
                Given::Globals(buffer) => buffer.as_entire_binding(),
                Given::Block => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: blocks,
                    offset: 0,
                    size: wgpu::BufferSize::new(SPRITE_BLOCK as u64),
                }),
                Given::Image => wgpu::BindingResource::TextureView(draw.image),
                Given::NextImage => wgpu::BindingResource::TextureView(draw.next.map_or(draw.image, |next| next.0)),
                Given::Sampler => wgpu::BindingResource::Sampler(&programs.edges),
            };
            wgpu::BindGroupEntry { binding: *binding, resource }
        });
        let entries: Vec<_> = entries.collect();
        let desc = wgpu::BindGroupDescriptor { label: Some("sprite"), layout: &program.layout, entries: &entries };
        (program, device.create_bind_group(&desc))
    };
    let groups: Vec<_> = draws.iter().map(bind).collect();
    for (level, view) in (0..).zip(levels) {
        let ops = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sprites of an atlas"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops,
            })],
            ..Default::default()
        });
        for (draw, (program, group)) in draws.iter().zip(&groups) {
            let offset = [(draw.sprite * levels.len() as u32 + level) * stride];
            let reads_block = program.given.iter().any(|(_, given)| matches!(given, Given::Block));
            pass.set_pipeline(&program.pipeline);
            pass.set_bind_group(0, group, &offset[..usize::from(reads_block)]);
            // The programs find the share of the next image in the numbers of the vertices.
            let first = draw.next.map_or(0, |next| next.1) << 3;
            pass.draw(first..first + 6, 0..1);
        }
    }
}

/// Views of single frames (a sprite, a rank in its file) with all their levels: the programs read them up to the edges.
fn images(device: &wgpu::Device, queue: &wgpu::Queue, frames: &[(&Placed, u32)]) -> Vec<wgpu::TextureView> {
    let mut by_size: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (rank, (sprite, _)) in frames.iter().enumerate() {
        by_size.entry((sprite.width, sprite.height)).or_default().push(rank);
    }
    let mut views: BTreeMap<usize, wgpu::TextureView> = BTreeMap::new();
    let layers = device.limits().max_texture_array_layers as usize;
    for ((width, height), ranks) in &by_size {
        for ranks in ranks.chunks(layers) {
            let (mut texels, mut levels) = (Vec::new(), 1);
            for &rank in ranks {
                let (sprite, frame) = frames[rank];
                let [x, y] = sprite.frame(frame);
                levels = sprite.images.len() as u32;
                for (level, image) in sprite.images.iter().enumerate() {
                    let rows = image.rgba.chunks_exact(image.width as usize * 4);
                    for row in rows.skip((y >> level) as usize).take((height >> level) as usize) {
                        texels.extend_from_slice(&row[(x >> level) as usize * 4..][..(width >> level) as usize * 4]);
                    }
                }
            }
            let desc = wgpu::TextureDescriptor {
                label: Some("images of an atlas"),
                size: wgpu::Extent3d { width: *width, height: *height, depth_or_array_layers: ranks.len() as u32 },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            };
            let texture = device.create_texture_with_data(queue, &desc, Default::default(), &texels);
            views.extend((0..).zip(ranks).map(|(base_array_layer, rank)| {
                let one = wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                };
                (*rank, texture.create_view(&one))
            }));
        }
    }
    views.into_values().collect()
}
