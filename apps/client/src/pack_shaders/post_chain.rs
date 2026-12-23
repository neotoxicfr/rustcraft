//! Screen effects of the packs, drawn from their files (`docs/specs/resource-packs.md` § 6.1): those that the packs
//! replace or add, whether by the file of the effect or by one of its programs. The others stay hard-wired
//! (`post_fx.rs`). Nothing exists here for a stack whose packs have no effect.
//!
//! An effect is compiled on its first use, once per load of the resources. Its images are laid out like the game's,
//! first row at the bottom: the frame is turned over before the first pass and back after the last one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use rc_assets::Assets;
use rc_assets::texture::Image as Pixels;
use rc_data::shader_table::Pipeline;
use rc_pack_shaders::{
    Chain, Content, FRAME, InputSource, Judge, Orientation, Pass, Replaced, SIZES_BLOCK, SlotKind, Sources, Translated,
};
use wgpu::util::DeviceExt;

use super::PackShaderSources;
use super::uniforms::{self, FrameValues};
use crate::blur::work_texture;
use crate::post_fx::Effect;
use crate::render::upload::Uploader;

/// Format of every image an effect works on, in the game too.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Why an effect is not drawn from its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The game ignores it until the next load of the resources: absent, or impossible to draw.
    Ignored,
    /// One of its programs does not compile, not even with the game's own files: the game gives up the packs.
    Compile,
    /// The game draws it and this engine does not: our own effect stands in when it is one of those.
    NotOurs,
}

type Refused = (Refusal, String);

fn not_ours(why: impl ToString) -> Refused {
    (Refusal::NotOurs, why.to_string())
}

fn ignored(why: impl ToString) -> Refused {
    (Refusal::Ignored, why.to_string())
}

enum State {
    /// Not asked for since the resources were loaded.
    Unused,
    Ready(Box<Ready>),
    Refused(Refusal),
}

/// Whether the packs have to be given up: once per load of the resources.
#[derive(Default)]
enum GiveUp {
    #[default]
    Never,
    Wanted(String),
    Told,
}

pub(crate) struct PackEffects {
    shaders: Arc<PackShaderSources>,
    assets: Arc<Assets>,
    /// Effects of the packs; the place of one is its number ([`Effect::Pack`]).
    ids: Vec<String>,
    states: Vec<State>,
    /// Opened for the first effect asked for; `Some(None)`: missing.
    compiler: Option<Option<Compiler>>,
    give_up: GiveUp,
    turn: Option<Turn>,
}

impl PackEffects {
    /// `None`: the packs have no effect, or the compiler of the game is missing.
    pub fn new(shaders: Arc<PackShaderSources>, assets: Arc<Assets>) -> Option<PackEffects> {
        let ids: Vec<String> = shaders.replaced.chains.iter().cloned().collect();
        let states = ids.iter().map(|_| State::Unused).collect();
        let (compiler, give_up, turn) = (None, GiveUp::default(), None);
        let used = shaders.unjudged.is_none() && !ids.is_empty();
        used.then_some(PackEffects { shaders, assets, ids, states, compiler, give_up, turn })
    }

    /// Number of the effect `id` if the packs decide of it, even by hiding it.
    pub fn number(&self, id: &str) -> Option<u16> {
        let id = rc_assets::source::parse_id(id)?;
        self.ids.binary_search(&id).ok()?.try_into().ok()
    }

    pub fn id(&self, number: u16) -> &str {
        &self.ids[usize::from(number)]
    }

    /// An effect did not compile since the last call: why.
    pub fn take_failure(&mut self) -> Option<String> {
        match std::mem::replace(&mut self.give_up, GiveUp::Told) {
            GiveUp::Wanted(why) => Some(why),
            before => {
                self.give_up = before;
                None
            }
        }
    }

    /// Before a frame of `size` that applies `effects`: builds the effects of the packs on their first use, takes out
    /// those the game ignores, and gives back the images of those no longer asked for, their kept ones included.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: (wgpu::TextureFormat, (u32, u32)),
        effects: &mut Vec<Effect>,
    ) {
        for (number, state) in (0..).zip(&mut self.states) {
            if let State::Ready(ready) = state
                && !effects.contains(&Effect::Pack(number))
            {
                ready.images = None;
            }
        }
        effects.retain_mut(|effect| {
            let Effect::Pack(number) = *effect else { return true };
            let n = usize::from(number);
            if matches!(self.states[n], State::Unused) {
                self.states[n] = match self.build(n, device, queue) {
                    Ok(ready) => State::Ready(Box::new(ready)),
                    Err(refused) => self.refused(n, refused),
                };
            }
            if let State::Ready(ready) = &mut self.states[n] {
                let turn = self.turn.get_or_insert_with(|| Turn::new(device, frame.0));
                let chain = &self.shaders.replaced.sources.chains[&self.ids[n]];
                if let Err(refused) = ready.fit(device, queue, chain, turn, frame) {
                    self.states[n] = self.refused(n, refused);
                }
            }
            match self.states[n] {
                State::Ready(_) => true,
                State::Refused(Refusal::NotOurs) => Effect::from_id(&self.ids[n]).map(|own| *effect = own).is_some(),
                _ => false,
            }
        });
    }

    fn refused(&mut self, n: usize, (refusal, why): Refused) -> State {
        let id = &self.ids[n];
        let then = match refusal {
            Refusal::Ignored => "ignored until the resources are loaded again",
            Refusal::Compile => "it does not compile",
            Refusal::NotOurs => "not drawn from its files",
        };
        eprintln!("screen effect {id}: {then}: {why}");
        if refusal == Refusal::Compile && matches!(self.give_up, GiveUp::Never) {
            self.give_up = GiveUp::Wanted(format!("screen effect {id}: {why}"));
        }
        State::Refused(refusal)
    }

    fn build(&mut self, n: usize, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Ready, Refused> {
        let sources = &self.shaders.replaced.sources;
        let chain = playable(sources, &self.ids[n])?;
        let compiler = self.compiler.get_or_insert_with(Compiler::open);
        let compiler = compiler.as_ref().ok_or_else(|| not_ours("no compiler"))?;
        let dx12 = device.adapter_info().backend == wgpu::Backend::Dx12;
        let passes = compiler.passes(&self.ids[n], chain, sources, dx12)?;
        guarded(device, || Ready::new(device, queue, &self.assets, chain, &passes)).map_err(not_ours)?
    }

    /// Draws the effect `number`, made ready by [`PackEffects::prepare`], over `frame`.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        number: u16,
        queue: &wgpu::Queue,
        up: &mut Uploader,
        enc: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
        frame_view: &wgpu::TextureView,
        values: &FrameValues,
        timer: Option<&crate::gpu_time::GpuTimer>,
    ) {
        let n = usize::from(number);
        let (Some(State::Ready(ready)), Some(turn)) = (self.states.get_mut(n), &self.turn) else { return };
        let chain = &self.shaders.replaced.sources.chains[&self.ids[n]];
        let Ready { passes, frame_values, images: Some(images), .. } = &mut **ready else { return };
        if passes.is_empty() {
            return;
        }
        for (name, buffer) in frame_values {
            up.write(queue, buffer, 0, &values.block(name).unwrap_or_default());
        }
        if let Some((copy, over, _)) = &images.frame {
            enc.copy_texture_to_texture(frame.as_image_copy(), copy.as_image_copy(), copy.size());
            draw(enc, &turn.over, over, &images.by_id[FRAME].view, timer);
        }
        for (id, target) in &chain.targets {
            let Some(image) = images.by_id.get_mut(id) else { continue };
            if std::mem::take(&mut image.fresh) || !target.persistent {
                clear(enc, &image.view, target.clear_color);
            }
        }
        for (pass, bindings) in passes.iter().zip(&images.bindings) {
            let output = &chain.passes[pass.rank].output;
            if let Some(before) = &bindings.output_before {
                let output = &images.by_id[output].texture;
                enc.copy_texture_to_texture(output.as_image_copy(), before.as_image_copy(), before.size());
            }
            draw(enc, &pass.pipeline, &bindings.group, &images.by_id[output].view, timer);
        }
        if let Some((.., back)) = &images.frame {
            draw(enc, &turn.back, back, frame_view, timer);
        }
    }

    #[cfg(test)]
    pub(super) fn refusal(&self, number: u16) -> Option<Refusal> {
        match self.states[usize::from(number)] {
            State::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }

    /// Images now allocated for the effect `number`.
    #[cfg(test)]
    pub(super) fn images(&self, number: u16) -> usize {
        match &self.states[usize::from(number)] {
            State::Ready(ready) => ready.images.as_ref().map_or(0, |images| images.by_id.len()),
            _ => 0,
        }
    }
}

/// The effect `id` if it may be applied to the frame: it exists, and the only image of the game it names is the frame.
fn playable<'a>(sources: &'a Sources, id: &str) -> Result<&'a Chain, Refused> {
    let chain = sources.chains.get(id).ok_or_else(|| ignored("no such effect"))?;
    match chain.images_of_the_game().into_iter().find(|image| *image != FRAME) {
        Some(image) => Err(ignored(format!("no image {image} for an effect of the frame"))),
        None => Ok(chain),
    }
}

/// Effects of `replaced` that the game would draw and that would end in [`Refusal::NotOurs`], but for what only a card can
/// tell. Compiles them: not for the thread that draws.
pub(super) fn left_out(replaced: &Replaced) -> BTreeSet<String> {
    let compiler = OnceLock::new();
    let left_out = |id: &&String| {
        let Ok(chain) = playable(&replaced.sources, id) else { return false };
        if chain.passes.is_empty() {
            return false;
        }
        let Some(compiler) = compiler.get_or_init(Compiler::open) else { return false };
        match compiler.passes(id, chain, &replaced.sources, false) {
            Ok(run) => run.iter().any(|(rank, ..)| {
                chain.passes[*rank].inputs.iter().any(|input| reads_the_depth_of_the_frame(chain, &input.source))
            }),
            Err((refusal, _)) => refusal == Refusal::NotOurs,
        }
    };
    replaced.chains.iter().filter(left_out).cloned().collect()
}

fn reads_the_depth_of_the_frame(chain: &Chain, source: &InputSource) -> bool {
    matches!(source, InputSource::Target { id, depth: true } if !chain.targets.contains_key(id))
}

/// A pass that the game runs: its rank, its pipeline and its modules for our card.
type Compiled = (usize, Pipeline, Translated);

/// Compiler of the installed game.
pub(super) struct Compiler {
    judge: Judge,
    /// Shaders of the game alone, read once a pass needs them.
    game: OnceLock<Sources>,
}

impl Compiler {
    pub fn open() -> Option<Compiler> {
        let install = rc_data::locate("26.3").map_err(|e| eprintln!("screen effects of the packs: {e}")).ok()?;
        Some(Compiler { judge: Judge::open(&install)?, game: OnceLock::new() })
    }

    fn game(&self) -> &Sources {
        self.game.get_or_init(|| {
            let assets = rc_data::locate("26.3").ok().map(|i| Assets::for_install(&i.client_jar, &[], None));
            assets.and_then(Result::ok).map(|assets| rc_pack_shaders::game_sources(&assets)).unwrap_or_default()
        })
    }

    /// Passes the game runs, in their order. Every pass has to compile, those it does not run too. One that does not is
    /// built with the files of the game, like in the game: a pack that spoils a program of the game's own effects
    /// changes nothing.
    pub fn passes(&self, id: &str, chain: &Chain, sources: &Sources, dx12: bool) -> Result<Vec<Compiled>, Refused> {
        let mut accepted = Vec::new();
        for (rank, pass) in chain.passes.iter().enumerate() {
            let pipeline = pass.pipeline(&format!("{id}/{rank}"));
            let from = match self.judge.pipeline(&pipeline, sources) {
                Ok(()) => sources,
                Err(why) => {
                    let game = self.game();
                    self.judge.pipeline(&pipeline, game).map_err(|_| (Refusal::Compile, why.clone()))?;
                    eprintln!("screen effect {id}: pass {rank} built with the game's own shaders: {why}");
                    game
                }
            };
            accepted.push((pipeline, from));
        }
        let run = chain.passes_run();
        let accepted = accepted.into_iter().enumerate().filter(|(rank, _)| run.contains(rank));
        accepted
            .map(|(rank, (pipeline, from))| {
                let translated = self.judge.translate(&[&pipeline], from, Orientation::Game, dx12).pop();
                let translated = translated.unwrap_or_else(|| Err("no answer".into()));
                translated.map(|t| (rank, pipeline, t)).map_err(|why| not_ours(format!("pass {rank}: {why}")))
            })
            .collect()
    }
}

/// What a pass reads at a binding.
enum Given {
    Buffer(wgpu::Buffer),
    /// Sizes of the images of the pass: written once they are known.
    Sizes(wgpu::Buffer),
    /// Image and sampler of the input of this rank.
    Image(usize),
    Sampler(usize),
}

struct ReadyPass {
    rank: usize,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    given: Vec<(u32, Given)>,
}

/// An effect whose programs are on the card.
struct Ready {
    passes: Vec<ReadyPass>,
    /// Blocks written on every frame ([`FrameValues::block`]), by name.
    frame_values: Vec<(String, wgpu::Buffer)>,
    /// Images read from the files, by identifier.
    files: BTreeMap<String, Image>,
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
    /// Made for a size of the frame.
    images: Option<Images>,
}

struct Image {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Never cleared since it was made.
    fresh: bool,
}

impl Image {
    fn new(texture: wgpu::Texture) -> Image {
        Image { view: texture.create_view(&Default::default()), texture, fresh: true }
    }

    fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }
}

struct Images {
    size: (u32, u32),
    /// Images the passes that run name, and every one that is kept; [`FRAME`]: the frame, turned over.
    by_id: BTreeMap<String, Image>,
    /// Copy of the frame, then bindings to turn it over and back; `None`: the effect never looks at the frame.
    frame: Option<(wgpu::Texture, wgpu::BindGroup, wgpu::BindGroup)>,
    /// By pass that runs.
    bindings: Vec<Bindings>,
}

struct Bindings {
    group: wgpu::BindGroup,
    /// For a pass that reads the image it draws into: that image, copied just before.
    output_before: Option<wgpu::Texture>,
}

impl Ready {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        assets: &Assets,
        chain: &Chain,
        compiled: &[Compiled],
    ) -> Result<Ready, Refused> {
        let uniform = |name: &str, mut bytes: Vec<u8>, at_least: u32| {
            // The program may declare more than the file gives: zeros.
            bytes.resize(bytes.len().max(at_least as usize).next_multiple_of(16), 0);
            let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(name), contents: &bytes, usage })
        };
        let mut frame_values = Vec::new();
        let mut files = BTreeMap::new();
        let mut passes = Vec::new();
        for (rank, pipeline, translated) in compiled {
            let pass = &chain.passes[*rank];
            let (mut entries, mut given) = (Vec::new(), Vec::new());
            for slot in &translated.slots {
                let name = slot.resource.map_or("", |i| &pipeline.resources[i].name);
                let input = || pass.inputs.iter().position(|i| rc_pack_shaders::resource_of(&i.sampler) == name);
                let buffer = wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                };
                let (ty, what) = match (slot.kind, input()) {
                    // The game gives the image last, where the program expects the block.
                    (SlotKind::Block { .. }, Some(_)) => {
                        return Err(ignored(format!("pass {rank}: {name}: an image given for a block")));
                    }
                    (SlotKind::Block { size }, None) => {
                        // The values of the file go over those of the game.
                        let values = pass.uniforms.get(name).filter(|values| !values.is_empty());
                        let given = if let Some(values) = values {
                            Given::Buffer(uniform(name, uniforms::block(values), size))
                        } else if name == SIZES_BLOCK {
                            Given::Sizes(uniform(name, vec![0; 8 * (1 + pass.inputs.len())], size))
                        } else if let Some(bytes) = FrameValues::default().block(name) {
                            let of_the_frame = uniform(name, bytes, size);
                            frame_values.push((name.to_owned(), of_the_frame.clone()));
                            Given::Buffer(of_the_frame)
                        } else {
                            return Err(ignored(format!("pass {rank}: no value for {name}")));
                        };
                        (buffer, given)
                    }
                    (SlotKind::Image { cube: false, content: Content::Float }, Some(input)) => {
                        let ty = wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        };
                        (ty, Given::Image(input))
                    }
                    (SlotKind::Sampler { comparison: false }, Some(input)) => {
                        (wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), Given::Sampler(input))
                    }
                    (kind, _) => return Err(not_ours(format!("pass {rank}: {name}: {kind:?}"))),
                };
                let mut visibility = wgpu::ShaderStages::empty();
                visibility.set(wgpu::ShaderStages::VERTEX, slot.in_vertex);
                visibility.set(wgpu::ShaderStages::FRAGMENT, slot.in_fragment);
                entries.push(wgpu::BindGroupLayoutEntry { binding: slot.binding, visibility, ty, count: None });
                given.push((slot.binding, what));
            }
            for input in &pass.inputs {
                match &input.source {
                    source if reads_the_depth_of_the_frame(chain, source) => {
                        return Err(not_ours(format!("pass {rank}: it reads the depth of the frame")));
                    }
                    InputSource::Texture { location, .. } if !files.contains_key(location) => {
                        files.insert(location.clone(), file(device, queue, assets, location));
                    }
                    _ => {}
                }
            }
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(&pipeline.name),
                entries: &entries,
            });
            let pipeline = render_pipeline(device, pipeline, translated, &layout);
            passes.push(ReadyPass { rank: *rank, pipeline, layout, given });
        }
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("effect of a pack"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let (linear, nearest) = (sampler(wgpu::FilterMode::Linear), sampler(wgpu::FilterMode::Nearest));
        Ok(Ready { passes, frame_values, files, linear, nearest, images: None })
    }

    /// Makes the images for a frame of this format and size, unless they are there. An image that is kept from one
    /// frame to the next keeps its content if its own size does not change. `Err`: one is too large for the card.
    fn fit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        chain: &Chain,
        turn: &Turn,
        (format, size): (wgpu::TextureFormat, (u32, u32)),
    ) -> Result<(), Refused> {
        if self.images.as_ref().is_some_and(|images| images.size == size) {
            return Ok(());
        }
        let mut before = self.images.take().map(|images| images.by_id).unwrap_or_default();
        let named = self.passes.iter().flat_map(|pass| chain.passes[pass.rank].images());
        let kept = chain.targets.iter().filter(|(_, target)| target.persistent).map(|(id, _)| id.as_str());
        let mut wanted: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
        for id in named.chain(kept) {
            let own = chain.targets.get(id);
            let side = |declared: Option<i32>, frame: u32| declared.map_or(frame, |n| n.unsigned_abs());
            let size = own.map_or(size, |target| (side(target.width, size.0), side(target.height, size.1)));
            if size.0.max(size.1) > device.limits().max_texture_dimension_2d {
                return Err(ignored(format!("image {id} of {} x {}", size.0, size.1)));
            }
            wanted.insert(id, size);
        }
        let made = guarded(device, || {
            let usage = wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC;
            let one = |(id, size): (&str, (u32, u32))| {
                let kept = chain.targets.get(id).is_some_and(|target| target.persistent);
                let same = before.remove(id).filter(|image| kept && image.size() == size);
                let image = same.unwrap_or_else(|| Image::new(work_texture(device, id, size, FORMAT, usage)));
                (id.to_owned(), image)
            };
            let by_id: BTreeMap<String, Image> = wanted.into_iter().map(one).collect();
            let bindings = self.passes.iter().map(|pass| self.bindings(device, queue, chain, pass, &by_id)).collect();
            let frame = by_id.get(FRAME).filter(|_| !chain.targets.contains_key(FRAME)).map(|over| {
                let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
                let copy = work_texture(device, "frame for the effect of a pack", size, format, usage);
                let from = turn.bind(device, &copy.create_view(&Default::default()));
                (copy, from, turn.bind(device, &over.view))
            });
            Images { size, by_id, frame, bindings }
        });
        self.images = Some(made.map_err(ignored)?);
        Ok(())
    }

    fn bindings(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        chain: &Chain,
        pass: &ReadyPass,
        by_id: &BTreeMap<String, Image>,
    ) -> Bindings {
        let Pass { inputs, output, .. } = &chain.passes[pass.rank];
        let reads_output = inputs
            .iter()
            .any(|input| matches!(&input.source, InputSource::Target { id, depth: false } if id == output));
        let binding = wgpu::TextureUsages::TEXTURE_BINDING;
        let output_before = reads_output.then(|| {
            let usage = binding | wgpu::TextureUsages::COPY_DST;
            work_texture(device, "output of a pass that reads it", by_id[output].size(), FORMAT, usage)
        });
        // Every image has its own size, whatever the file says of those it reads from the packs.
        let images: Vec<((u32, u32), wgpu::TextureView)> = inputs
            .iter()
            .map(|input| match &input.source {
                InputSource::Texture { location, .. } => {
                    (self.files[location].size(), self.files[location].view.clone())
                }
                InputSource::Target { id, depth: false } => {
                    let before = output_before.as_ref().filter(|_| id == output);
                    let view = before.map_or_else(|| by_id[id].view.clone(), |b| b.create_view(&Default::default()));
                    (by_id[id].size(), view)
                }
                // Nothing draws into the depth of an image of the effect: zeros, as a new texture holds.
                InputSource::Target { id, depth: true } => {
                    let size = by_id[id].size();
                    let zeros = work_texture(device, "empty depth", size, wgpu::TextureFormat::R8Unorm, binding);
                    (size, zeros.create_view(&Default::default()))
                }
            })
            .collect();
        let mut entries = Vec::new();
        for (binding, given) in &pass.given {
            let resource = match given {
                Given::Buffer(buffer) => buffer.as_entire_binding(),
                Given::Sizes(buffer) => {
                    let sizes = [by_id[output].size()].into_iter().chain(images.iter().map(|(size, _)| *size));
                    queue.write_buffer(buffer, 0, &uniforms::sizes(sizes));
                    buffer.as_entire_binding()
                }
                Given::Image(input) => wgpu::BindingResource::TextureView(&images[*input].1),
                Given::Sampler(input) => {
                    wgpu::BindingResource::Sampler(if inputs[*input].bilinear { &self.linear } else { &self.nearest })
                }
            };
            entries.push(wgpu::BindGroupEntry { binding: *binding, resource });
        }
        let desc =
            wgpu::BindGroupDescriptor { label: Some("effect of a pack"), layout: &pass.layout, entries: &entries };
        Bindings { group: device.create_bind_group(&desc), output_before }
    }
}

/// Image `location` of the packs, or the missing texture of the game.
fn file(device: &wgpu::Device, queue: &wgpu::Queue, assets: &Assets, location: &str) -> Image {
    let (ns, path) = location.split_once(':').unwrap_or(("minecraft", location));
    let pixels = assets.image(&format!("assets/{ns}/textures/effect/{path}.png"));
    let limit = device.limits().max_texture_dimension_2d;
    let pixels = pixels.filter(|p| p.width.max(p.height) <= limit).unwrap_or_else(|| Pixels::missing(16));
    let size = wgpu::Extent3d { width: pixels.width, height: pixels.height, depth_or_array_layers: 1 };
    let desc = wgpu::TextureDescriptor {
        label: Some(location),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    Image::new(device.create_texture_with_data(queue, &desc, Default::default(), &pixels.rgba))
}

fn render_pipeline(
    device: &wgpu::Device,
    pipeline: &Pipeline,
    translated: &Translated,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let label = Some(pipeline.name.as_str());
    let module = |module: &_| {
        let source = wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(Clone::clone(module)));
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label, source })
    };
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label,
        bind_group_layouts: &[Some(layout)],
        ..Default::default()
    });
    // An output the program does not write keeps what it held.
    let write_mask = if translated.outputs.contains(&0) { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() };
    let clockwise = Orientation::Game.front_is_clockwise();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label,
        layout: Some(&layout),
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
            targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask })],
        }),
        primitive: wgpu::PrimitiveState {
            front_face: if clockwise { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
            cull_mode: pipeline.cull.then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Turns the frame over, and back.
struct Turn {
    layout: wgpu::BindGroupLayout,
    over: wgpu::RenderPipeline,
    back: wgpu::RenderPipeline,
}

impl Turn {
    fn new(device: &wgpu::Device, frame: wgpu::TextureFormat) -> Turn {
        let label = Some("frame turned over");
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("turn_over.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let to = |format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label,
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Turn { over: to(FORMAT), back: to(frame), layout }
    }

    fn bind(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame turned over"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }],
        })
    }
}

/// Three vertices over the whole of `output`, which keeps what they do not write.
fn draw(
    enc: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    bindings: &wgpu::BindGroup,
    output: &wgpu::TextureView,
    timer: Option<&crate::gpu_time::GpuTimer>,
) {
    let mut pass = begin(enc, output, wgpu::LoadOp::Load, timer);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    pass.draw(0..3, 0..1);
}

fn clear(enc: &mut wgpu::CommandEncoder, image: &wgpu::TextureView, argb: i32) {
    let [b, g, r, a] = argb.to_le_bytes().map(|c| f64::from(c) / 255.0);
    drop(begin(enc, image, wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }), None));
}

fn begin<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    output: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    timer: Option<&crate::gpu_time::GpuTimer>,
) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("effect of a pack"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: output,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        timestamp_writes: timer.and_then(|t| t.pass("image effect", crate::gpu_time::Role::Inner)),
        ..Default::default()
    })
}

/// `make`, whose mistakes for the card are an `Err` instead of the end of the game.
fn guarded<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> Result<T, String> {
    use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
    let scopes = [Internal, OutOfMemory, Validation].map(|filter| device.push_error_scope(filter));
    let made = make();
    // The last one opened closes first.
    let errors = scopes.into_iter().rev().filter_map(|scope| pollster::block_on(scope.pop()));
    match errors.last() {
        Some(error) => Err(error.to_string()),
        None => Ok(made),
    }
}
