//! Full-screen copies of the game drawn with the programs of the packs (`docs/specs/resource-packs.md` § 6.1): the
//! outlines of the glowing entities laid over the frame, the depth of the hand laid over the world's, and the copies of
//! improved transparency. Those that no pack replaces stay ours, drawn by the code that asks for them.

use glam::Mat4;
use rc_data::shader_table::{Pipeline, ShaderTable};
use rc_pack_shaders::{Content, FRAME_BLOCK, Judge, Orientation, Replaced, SlotKind, Sources, Stage, Translated};

use super::pipelines::{Target, render_pipeline};
use super::post_chain::guarded;
use super::uniforms::{Block, FrameValues};
use crate::render::upload::Uploader;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FullScreen {
    /// Outlines of the glowing entities, over the frame.
    Outline,
    /// Depth of the hand, over the world's.
    HandDepth,
    /// Improved transparency: bounds of the depths before their culling, in the four numbers of the game.
    Bounds,
    /// Improved transparency: depth of the solids, for the clouds.
    CloudDepth,
    /// Improved transparency: depth of the solids, for the water hidden by the boats.
    WaterDepth,
    /// Improved transparency: culling of the bounds, over a copy of them, by what lets nothing through.
    Cull,
    /// Improved transparency: all that it gathered, over the frame.
    Composite,
}

impl FullScreen {
    /// Images that it reads, under their names in its program.
    fn images(self) -> &'static [&'static str] {
        match self {
            FullScreen::Cull => &["DepthBoundsSampler"],
            FullScreen::Composite => &["Coeff0", "Coeff1", "Coeff2", "Coeff3", "DepthBoundsSampler", "Sampler0"],
            _ => &["InSampler"],
        }
    }

    fn orientation(self) -> Orientation<'static> {
        Orientation::Screen { images: self.images() }
    }
}

/// Pipeline of each and its fragment program; the vertex program is the same.
const ALL: [(FullScreen, &str, &str); 7] = [
    (FullScreen::Outline, "minecraft:pipeline/entity_outline_blit", "minecraft:core/blit_screen"),
    (FullScreen::HandDepth, "minecraft:pipeline/integrate_depth", "minecraft:core/integrate_depth"),
    (FullScreen::Bounds, "minecraft:pipeline/blit_depth_bounds", "minecraft:core/blit_screen"),
    (FullScreen::CloudDepth, "minecraft:pipeline/blit_depth_during_depth_bounds", "minecraft:core/blit_depth"),
    (FullScreen::WaterDepth, "minecraft:pipeline/blit_depth", "minecraft:core/blit_depth"),
    (FullScreen::Cull, "minecraft:pipeline/oit_depth_bounds_cull", "minecraft:core/oit_depth_bounds_cull"),
    (FullScreen::Composite, "minecraft:pipeline/oit_composite", "minecraft:core/oit_composite"),
];
const VERTEX: &str = "minecraft:core/screenquad";

enum State {
    /// Not replaced by the packs, or impossible to draw their way.
    Ours,
    /// Replaced, not asked for since the resources were loaded.
    Unused,
    Ready(Program),
}

struct Program {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    given: Vec<(u32, Given)>,
}

#[derive(Clone, Copy)]
enum Given {
    Globals,
    Projection,
    Height,
    /// By its rank in [`FullScreen::images`].
    Image(usize),
    Sampler,
}

/// What the programs read besides the image.
struct Shared {
    globals: wgpu::Buffer,
    projection: wgpu::Buffer,
    height: wgpu::Buffer,
    nearest: wgpu::Sampler,
}

pub(crate) struct Copies {
    /// In the order of [`ALL`].
    states: [State; ALL.len()],
    shared: Option<Shared>,
}

impl Copies {
    pub fn new(replaced: &Replaced) -> Copies {
        let of_a_pack = |id: &str, stage| replaced.programs.iter().any(|p| p.id == id && p.stage == stage);
        let state = |(_, _, fragment): (FullScreen, &str, &str)| {
            let of_a_pack = of_a_pack(VERTEX, Stage::Vertex) || of_a_pack(fragment, Stage::Fragment);
            if of_a_pack { State::Unused } else { State::Ours }
        };
        Copies { states: ALL.map(state), shared: None }
    }

    /// The packs replace one of them.
    pub fn any(&self) -> bool {
        self.states.iter().any(|state| !matches!(state, State::Ours))
    }

    /// The packs replace one of those of improved transparency: its bounds have to be laid out like the game's.
    pub fn of_transparency(&self) -> bool {
        let [_, _, transparency @ ..] = &self.states;
        transparency.iter().any(|state| !matches!(state, State::Ours))
    }

    /// Before a frame of this format that draws the copies `asked`: builds those of the packs on their first use, and
    /// gives them the `values` of the frame, with the projection of the world under improved transparency. `judge`:
    /// opened if one has to be built.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare<'j>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        up: &mut Uploader,
        format: wgpu::TextureFormat,
        (values, projection): (&FrameValues, Option<Mat4>),
        judge: impl FnOnce() -> Option<&'j Judge>,
        sources: &Sources,
        asked: impl Fn(FullScreen) -> bool,
    ) {
        let asked: Vec<usize> = (0..ALL.len()).filter(|&n| asked(ALL[n].0)).collect();
        if asked.iter().any(|&n| matches!(self.states[n], State::Unused)) {
            let table = rc_data::shader_table(rc_data::game::VERSION).map_err(|e| e.to_string());
            let build = Build { device, format, judge: judge(), sources, table };
            for &n in &asked {
                if matches!(self.states[n], State::Unused) {
                    let (copy, name, _) = ALL[n];
                    self.states[n] = match build.program(copy, name) {
                        Ok(program) => State::Ready(program),
                        Err(why) => {
                            eprintln!("shaders of packs: {name}: not drawn with them: {why}");
                            State::Ours
                        }
                    };
                }
            }
        }
        if !asked.iter().any(|&n| matches!(self.states[n], State::Ready(_))) {
            return;
        }
        let globals = values.block(FRAME_BLOCK).unwrap_or_default();
        let shared = self.shared.get_or_insert_with(|| {
            let uniform = |label, size| {
                let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
                device.create_buffer(&wgpu::BufferDescriptor { label, size, usage, mapped_at_creation: false })
            };
            Shared {
                globals: uniform(Some("values of the frame for a full-screen copy"), GLOBALS_BYTES),
                projection: uniform(Some("projection of the world for a full-screen copy"), PROJECTION_BYTES),
                height: uniform(Some("height of the frame for a full-screen copy"), 16),
                nearest: device.create_sampler(&wgpu::SamplerDescriptor::default()),
            }
        });
        up.write(queue, &shared.globals, 0, &globals);
        up.write(queue, &shared.height, 0, &(values.size.1 as f32).to_le_bytes());
        if let Some(projection) = projection {
            up.write(queue, &shared.projection, 0, &Block::Projection(projection).bytes());
        }
    }

    /// Pipeline and bind group 0 that copy `image` with the program of the packs; `None`: this copy is ours to make.
    pub fn bound(
        &self,
        copy: FullScreen,
        device: &wgpu::Device,
        image: &wgpu::TextureView,
    ) -> Option<(wgpu::RenderPipeline, wgpu::BindGroup)> {
        self.bound_to(copy, device, &[image])
    }

    /// The same with several images, in the order of [`FullScreen::images`].
    pub fn bound_to(
        &self,
        copy: FullScreen,
        device: &wgpu::Device,
        images: &[&wgpu::TextureView],
    ) -> Option<(wgpu::RenderPipeline, wgpu::BindGroup)> {
        let State::Ready(program) = &self.states[copy as usize] else { return None };
        let shared = self.shared.as_ref()?;
        let entry = |(binding, given): &(u32, Given)| {
            let resource = match given {
                Given::Globals => shared.globals.as_entire_binding(),
                Given::Projection => shared.projection.as_entire_binding(),
                Given::Height => shared.height.as_entire_binding(),
                Given::Image(rank) => wgpu::BindingResource::TextureView(images.get(*rank)?),
                Given::Sampler => wgpu::BindingResource::Sampler(&shared.nearest),
            };
            Some(wgpu::BindGroupEntry { binding: *binding, resource })
        };
        let entries: Vec<_> = program.given.iter().map(entry).collect::<Option<_>>()?;
        let (label, layout) = (Some("full-screen copy of a pack"), &program.layout);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label, layout, entries: &entries });
        Some((program.pipeline.clone(), group))
    }

    /// Copies `image` into the targets of `pass`; `false`: nothing is drawn, this copy is ours to make.
    pub fn draw(
        &self,
        copy: FullScreen,
        device: &wgpu::Device,
        pass: &mut wgpu::RenderPass<'_>,
        image: &wgpu::TextureView,
    ) -> bool {
        let Some((pipeline, group)) = self.bound(copy, device, image) else { return false };
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        true
    }

    /// Lays the depth of the hand over the world's with the program of the packs; `false`: nothing is drawn.
    pub fn lay_hand_depth(
        &self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        hand: &wgpu::TextureView,
        world: &wgpu::TextureView,
    ) -> bool {
        if !matches!(self.states[FullScreen::HandDepth as usize], State::Ready(_)) {
            return false;
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth of the hand"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: world,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        self.draw(FullScreen::HandDepth, device, &mut pass, hand)
    }
}

/// Names (`minecraft:core/…`) of the programs of the packs behind a copy that `judge` cannot translate.
pub(super) fn left_out(replaced: &Replaced, judge: &Judge) -> Vec<String> {
    let copies = Copies::new(replaced);
    let Some(table) = copies.any().then(|| rc_data::shader_table(rc_data::game::VERSION).ok()).flatten() else { return Vec::new() };
    let mut names = Vec::new();
    for ((copy, name, fragment), state) in ALL.iter().zip(&copies.states) {
        let pipeline = table.pipelines.iter().find(|p| p.name == *name).filter(|_| matches!(state, State::Unused));
        let translated = pipeline.map(|p| judge.translate(&[p], &replaced.sources, copy.orientation(), false).pop());
        if matches!(translated, Some(Some(Err(_)) | None)) {
            let guilty = [VERTEX, fragment].into_iter().filter(|id| replaced.programs.iter().any(|p| p.id == *id));
            names.extend(guilty.map(str::to_owned));
        }
    }
    names
}

/// Of [`FRAME_BLOCK`], as [`FrameValues`] writes it.
const GLOBALS_BYTES: u64 = 48;
const PROJECTION_BYTES: u64 = 64;

struct Build<'a> {
    device: &'a wgpu::Device,
    format: wgpu::TextureFormat,
    judge: Option<&'a Judge>,
    sources: &'a Sources,
    table: Result<ShaderTable, String>,
}

impl Build<'_> {
    fn program(&self, copy: FullScreen, name: &str) -> Result<Program, String> {
        let judge = self.judge.ok_or("no compiler")?;
        let table = self.table.as_ref()?;
        let pipeline = table.pipelines.iter().find(|p| p.name == name).ok_or("no such pipeline")?;
        let dx12 = self.device.adapter_info().backend == wgpu::Backend::Dx12;
        let translated = judge.translate(&[pipeline], self.sources, copy.orientation(), dx12).pop();
        let translated = translated.unwrap_or_else(|| Err("no answer".into()))?;
        self.on_the_card(copy, pipeline, &translated)
    }

    fn on_the_card(&self, copy: FullScreen, pipeline: &Pipeline, translated: &Translated) -> Result<Program, String> {
        let (mut entries, mut given) = (Vec::new(), Vec::new());
        for slot in &translated.slots {
            let name = slot.resource.map_or("", |i| pipeline.resources[i].name.as_str());
            let block = wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            };
            let image = copy.images().iter().position(|image| *image == name);
            // Copied texel by texel: a depth, or numbers that a card may refuse to blend.
            let (ty, what) = match (name, image, slot.kind) {
                (FRAME_BLOCK, _, SlotKind::Block { size }) if u64::from(size) <= GLOBALS_BYTES => {
                    (block, Given::Globals)
                }
                ("Projection", _, SlotKind::Block { size }) if u64::from(size) <= PROJECTION_BYTES => {
                    (block, Given::Projection)
                }
                (_, _, SlotKind::TargetHeight) => (block, Given::Height),
                (_, Some(rank), SlotKind::Image { cube: false, content: Content::Float }) => {
                    let ty = wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    };
                    (ty, Given::Image(rank))
                }
                (_, Some(_), SlotKind::Sampler { comparison: false }) => {
                    (wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering), Given::Sampler)
                }
                (_, _, kind) => return Err(format!("{name}: {kind:?}")),
            };
            let mut visibility = wgpu::ShaderStages::empty();
            visibility.set(wgpu::ShaderStages::VERTEX, slot.in_vertex);
            visibility.set(wgpu::ShaderStages::FRAGMENT, slot.in_fragment);
            entries.push(wgpu::BindGroupLayoutEntry { binding: slot.binding, visibility, ty, count: None });
            given.push((slot.binding, what));
        }
        if matches!(copy, FullScreen::Cull | FullScreen::Composite) {
            let depth = Some(wgpu::TextureFormat::Depth32Float);
            let target = Target { color: self.format, depth, orientation: copy.orientation() };
            return guarded(self.device, || {
                let label = Some(pipeline.name.as_str());
                let desc = wgpu::BindGroupLayoutDescriptor { label, entries: &entries };
                let layout = self.device.create_bind_group_layout(&desc);
                let pipeline = render_pipeline(self.device, pipeline, translated, &layout, &target)?;
                Ok(Program { pipeline, layout, given })
            })?;
        }
        let target = |format, blend, write_mask| Some(wgpu::ColorTargetState { format, blend, write_mask });
        let all = if translated.outputs.contains(&0) { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() };
        let bounds = wgpu::TextureFormat::Rgba32Float;
        let targets = match copy {
            FullScreen::Outline => vec![target(
                self.format,
                Some(crate::entity_outline::OVER_THE_FRAME),
                all & crate::entity_outline::WRITTEN,
            )],
            FullScreen::Bounds => vec![target(bounds, None, all)],
            FullScreen::CloudDepth => vec![target(bounds, None, wgpu::ColorWrites::empty())],
            _ => Vec::new(),
        };
        let writes_depth = !matches!(copy, FullScreen::Outline | FullScreen::Bounds);
        let (device, label) = (self.device, Some(pipeline.name.as_str()));
        guarded(device, || {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label, entries: &entries });
            let module = |module: &_| {
                let source = wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(Clone::clone(module)));
                device.create_shader_module(wgpu::ShaderModuleDescriptor { label, source })
            };
            let clockwise = copy.orientation().front_is_clockwise();
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label,
                layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label,
                    bind_group_layouts: &[Some(&layout)],
                    ..Default::default()
                })),
                vertex: wgpu::VertexState {
                    module: &module(&translated.vertex),
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module(&translated.fragment),
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                primitive: wgpu::PrimitiveState {
                    front_face: if clockwise { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
                    cull_mode: pipeline.cull.then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(crate::entity_outline::depth_ignored(writes_depth)),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            Program { pipeline, layout, given }
        })
    }
}
