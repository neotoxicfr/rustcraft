//! Programs of the game turned into modules that wgpu draws with, on Vulkan and on DX12: compiled once more by the
//! game's compiler, changed ([`crate::rewrite`]), then read and checked by naga. Nothing goes to a card without this
//! check, whatever the pack.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use naga::{Binding, ImageClass, ImageDimension, ScalarKind, TypeInner};
use rayon::prelude::*;
use rc_data::shader_table::{Component, Format, Pipeline, ResourceKind};

use crate::compiler::Compiler;
use crate::judge::{self, Job};
use crate::rewrite::{self as spirv, Links};
use crate::{Judge, Sources, cache, link, reflect};

/// Order of the rows in the images a pipeline works on. In the game, the first row of an image is its bottom; in the
/// images we draw to the screen, its top.
#[derive(Clone, Copy, Debug)]
pub enum Orientation<'a> {
    /// Images filled and read like in the game: those of the screen effects, the light map, the atlases.
    Game,
    /// The target starts from its top, and so do the images bound to these resources (what an earlier pass drew). The
    /// others (atlases, files) are read as they are.
    Screen { images: &'a [&'a str] },
}

impl Orientation<'_> {
    /// Which faces are the front ones: clockwise (`true`) or counterclockwise, for wgpu. The back ones are those the
    /// pipelines with [`Pipeline::cull`] do not draw.
    pub fn front_is_clockwise(self) -> bool {
        matches!(self, Orientation::Game)
    }
}

/// A pipeline ready to be created. Two entry points named `main`.
#[derive(Clone, Debug)]
pub struct Translated {
    pub vertex: naga::Module,
    pub fragment: naga::Module,
    /// What the programs really read, all in group 0, by binding.
    pub slots: Vec<Slot>,
    /// Vertex data the vertex program really reads, by location.
    pub attributes: Vec<VertexInput>,
    /// Colour outputs that the fragment program writes. The game leaves the other targets of the pipeline as they are:
    /// their write mask must be empty.
    pub outputs: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub binding: u32,
    /// Rank in [`Pipeline::resources`]; `None`: [`SlotKind::TargetHeight`].
    pub resource: Option<usize>,
    pub kind: SlotKind,
    pub in_vertex: bool,
    pub in_fragment: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    /// Size in bytes that the programs read.
    Block { size: u32 },
    /// Two dimensions, or the six faces of a cube.
    Image { cube: bool, content: Content },
    /// Of the image of the same resource.
    Sampler { comparison: bool },
    /// Buffer of texels, given as an image of two dimensions, [`TEXELS_PER_ROW`](crate::TEXELS_PER_ROW) wide.
    Texels(Format),
    /// Buffer of texels of four whole 32-bit numbers, given as it is: a storage buffer that is only read.
    Storage,
    /// Block of our own: the height of the target in pixels, a 32-bit float.
    TargetHeight,
}

/// What a program expects of the texels of an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    Float,
    Sint,
    Uint,
    /// Read through a comparison sampler.
    Depth,
}

/// An attribute of a vertex buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexInput {
    pub location: u32,
    /// [`VertexBuffer::slot`](rc_data::shader_table::VertexBuffer::slot).
    pub buffer: u32,
    pub offset: u32,
    pub format: Format,
}

/// `clip_distances` and `primitive_index` are options of a card: creating the module fails without them, to be handled
/// like any program a card refuses.
const CAPABILITIES: Capabilities = Capabilities::MULTISAMPLED_SHADING
    .union(Capabilities::CUBE_ARRAY_TEXTURES)
    .union(Capabilities::CLIP_DISTANCES)
    .union(Capabilities::PRIMITIVE_INDEX)
    .union(Capabilities::LINEAR_INTERPOLATION);

/// Functions that naga does not read, or does not write for DX12, in plain GLSL: numbers of the instructions that show
/// their use (extended ones, plain ones), text.
const ADDITIONS: &[(&[u32], &[u32], &str)] = &[
    (
        &[34],
        &[],
        "mat2 rc_inverse(mat2 m){return mat2(m[1].y,-m[0].y,-m[1].x,m[0].x)/(m[0].x*m[1].y-m[1].x*m[0].y);}
mat3 rc_inverse(mat3 m){vec3 a=cross(m[1],m[2]);return transpose(mat3(a,cross(m[2],m[0]),cross(m[0],m[1])))/dot(m[0],a);}
mat4 rc_inverse(mat4 m){
vec3 a=m[0].xyz,b=m[1].xyz,c=m[2].xyz,d=m[3].xyz;vec4 w=vec4(m[0].w,m[1].w,m[2].w,m[3].w);
vec3 s=cross(a,b),t=cross(c,d),u=a*w.y-b*w.x,v=c*w.w-d*w.z;
return transpose(mat4(vec4(cross(b,v)+t*w.y,-dot(b,t)),vec4(cross(v,a)-t*w.x,dot(a,t)),
vec4(cross(d,u)+s*w.w,-dot(d,s)),vec4(cross(u,c)-s*w.z,dot(c,s))))/(dot(s,v)+dot(t,u));}
#define inverse rc_inverse
",
    ),
    (
        &[],
        &[147],
        "mat2 rc_outer(vec2 a,vec2 b){return mat2(a*b.x,a*b.y);}
mat3 rc_outer(vec3 a,vec3 b){return mat3(a*b.x,a*b.y,a*b.z);}
mat4 rc_outer(vec4 a,vec4 b){return mat4(a*b.x,a*b.y,a*b.z,a*b.w);}
#define outerProduct rc_outer
",
    ),
    (
        &[35, 36],
        &[],
        "#define RC_MODF(V) V rc_modf(V x,out V i){i=trunc(x);return x-i;}
RC_MODF(float) RC_MODF(vec2) RC_MODF(vec3) RC_MODF(vec4)
#define modf rc_modf
",
    ),
    (
        &[51, 52, 53],
        &[],
        "#define RC_EXP(V,I) V rc_frexp(V x,out I e){I b=floatBitsToInt(x),f=(b>>23)&255,n=min(f,I(1));e=(f-126)*n;\
return intBitsToFloat((b&~0x7f800000)|0x3f000000)*V(n);}\
V rc_ldexp(V x,I e){return x*intBitsToFloat((clamp(e,I(-126),I(127))+127)<<23);}
RC_EXP(float,int) RC_EXP(vec2,ivec2) RC_EXP(vec3,ivec3) RC_EXP(vec4,ivec4)
#define frexp rc_frexp
#define ldexp rc_ldexp
",
    ),
    // One sample per pixel, always: it is the centre.
    (&[76, 77], &[], "#define interpolateAtCentroid(v) (v)\n#define interpolateAtSample(v,n) (v)\n"),
];

impl Judge {
    /// Modules of pipelines that the game accepts; `Err`: valid for the game, but not something we can draw (reason for
    /// the log). `dx12`: the card is used through DX12. Shared between the threads of the common pool; the output of the
    /// compiler stays on the disk.
    pub fn translate(
        &self,
        pipelines: &[&Pipeline],
        sources: &Sources,
        orientation: Orientation<'_>,
        dx12: bool,
    ) -> Vec<Result<Translated, String>> {
        let additions: String = ADDITIONS.iter().map(|(.., text)| *text).collect();
        let key = |(program, defines): &Job<'_>| cache::key(program, defines, &additions, sources);
        let wanted: BTreeSet<Job<'_>> = pipelines.iter().flat_map(|p| judge::jobs(p)).collect();
        let kept: Vec<_> = wanted.into_par_iter().map(|job| (cache::read(&self.cache, &key(&job)), job)).collect();
        let (mut programs, mut missing) = (BTreeMap::new(), BTreeSet::new());
        for (spirv, job) in kept {
            match spirv {
                Some(spirv) => _ = programs.insert(job, Ok(spirv)),
                None => _ = missing.insert(job),
            }
        }
        if !missing.is_empty() {
            programs.extend(self.each(missing, |compiler, job| {
                let spirv = compile(compiler, job, sources)?;
                cache::write(&self.cache, &key(job), &spirv);
                Ok(spirv)
            }));
            cache::trim(&self.cache);
        }
        let one = |pipeline: &&Pipeline| {
            let [vertex, fragment] = judge::jobs(pipeline).map(|job| programs[&job].as_deref().map_err(String::clone));
            // The text of a program comes from anywhere, and naga is large.
            let translated = AssertUnwindSafe(|| translate(pipeline, vertex?, fragment?, orientation, dx12));
            catch_unwind(translated).unwrap_or_else(|_| Err("panic of the translation".into()))
        };
        pipelines.par_iter().map(one).collect()
    }
}

/// Completed with [`ADDITIONS`] only if it needs them: a program may have functions of its own by these names.
fn compile(compiler: &Compiler<'_>, (program, defines): &Job<'_>, sources: &Sources) -> Result<Vec<u8>, String> {
    let text = sources.programs.get(program).ok_or("no such file")?;
    let spirv = compiler.optimized(program, text, defines, sources)?;
    let words = reflect::words(&spirv)?;
    let module = spirv::Program::read(&words)?;
    let needed = ADDITIONS.iter().filter(|(extended, plain, _)| module.uses(extended, plain));
    let needed: String = needed.map(|(.., text)| *text).collect();
    if needed.is_empty() {
        return Ok(spirv);
    }
    Ok(compiler.optimized(program, &completed(text, &needed), defines, sources).unwrap_or(spirv))
}

/// `additions` after the lines that must come first.
fn completed(text: &str, additions: &str) -> String {
    let first = |line: &&str| {
        let word = line.trim_start().strip_prefix('#').unwrap_or_default().trim_start();
        word.starts_with("version") || word.starts_with("extension")
    };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let at = lines.iter().rposition(first).map_or(0, |i| i + 1);
    [&lines[..at].concat(), "\n", additions, &lines[at..].concat()].concat()
}

fn translate(
    pipeline: &Pipeline,
    vertex: &[u8],
    fragment: &[u8],
    orientation: Orientation<'_>,
    dx12: bool,
) -> Result<Translated, String> {
    let inputs = reflect::read(vertex)?.inputs;
    let fed = link::fed(pipeline, |name| inputs.iter().find(|i| i.name == name).map(|i| i.location));
    let (vertex, fragment) = (reflect::words(vertex)?, reflect::words(fragment)?);
    let (vertex, fragment) = (spirv::Program::read(&vertex)?, spirv::Program::read(&fragment)?);
    let links = Links {
        bindings: (0..).step_by(2).zip(&pipeline.resources).map(|(i, r)| (r.name.as_str(), i)).collect(),
        height: 2 * pipeline.resources.len() as u32,
        screen: match orientation {
            Orientation::Game => None,
            Orientation::Screen { images } => Some(images),
        },
        dx12,
        interpolation: fragment.interpolation()?,
    };
    let (vertex, vertex_info) = module(vertex.rewrite(&links)?, orientation)?;
    let (fragment, fragment_info) = module(fragment.rewrite(&links)?, orientation)?;

    let mut slots: BTreeMap<u32, Slot> = BTreeMap::new();
    for (module, info, in_vertex) in [(&vertex, &vertex_info, true), (&fragment, &fragment_info, false)] {
        for (handle, global) in module.global_variables.iter() {
            let Some(binding) = global.binding.as_ref().map(|b| b.binding) else { continue };
            if info.get_entry_point(0)[handle].is_empty() {
                continue;
            }
            let resource = pipeline.resources.get(binding as usize / 2);
            let name = resource.map_or("", |r| &r.name);
            let kind = slot_kind(resource.map(|r| r.kind), &module.types[global.ty].inner)
                .ok_or_else(|| format!("{name}: a kind of resource that no pipeline of the game gives"))?;
            let slot = slots.entry(binding).or_insert_with(|| Slot {
                binding,
                resource: resource.map(|_| binding as usize / 2),
                kind,
                in_vertex: false,
                in_fragment: false,
            });
            match (&mut slot.kind, kind) {
                (SlotKind::Block { size }, SlotKind::Block { size: other }) => *size = other.max(*size),
                (one, other) if *one != other => return Err(format!("{name}: read in two ways")),
                _ => {}
            }
            *(if in_vertex { &mut slot.in_vertex } else { &mut slot.in_fragment }) = true;
        }
    }

    let given = written(&vertex);
    for (location, inner) in read(&fragment) {
        if given.get(&location) != Some(&inner) {
            return Err(format!("location {location}: not what the vertex program writes"));
        }
    }
    let attribute = |location: u32| {
        let (buffer, attribute) = fed.get(&location).ok_or_else(|| format!("location {location}: no vertex data"))?;
        Ok(VertexInput { location, buffer: buffer.slot, offset: attribute.offset, format: attribute.format })
    };
    let attributes = read(&vertex).into_keys().map(attribute).collect::<Result<_, String>>()?;
    let outputs = written(&fragment).into_keys().collect();
    let slots = slots.into_values().collect();
    Ok(Translated { slots, attributes, outputs, vertex, fragment })
}

/// Reads and checks a module. `Orientation::Game`: naga turns the position over, as its images start from the top.
fn module(words: Vec<u32>, orientation: Orientation<'_>) -> Result<(naga::Module, ModuleInfo), String> {
    let options = naga::front::spv::Options {
        adjust_coordinate_space: matches!(orientation, Orientation::Game),
        strict_capabilities: true,
        block_ctx_dump_prefix: None,
    };
    let module = naga::front::spv::Frontend::new(words.into_iter(), &options).parse().map_err(|e| e.to_string())?;
    let info = Validator::new(ValidationFlags::all(), CAPABILITIES).validate(&module).map_err(|e| {
        let causes = std::iter::successors(Some(e.as_inner() as &dyn std::error::Error), |e| e.source());
        causes.map(|e| e.to_string()).collect::<Vec<_>>().join(": ")
    })?;
    Ok((module, info))
}

/// `resource`: `None` for our own block.
fn slot_kind(resource: Option<ResourceKind>, inner: &TypeInner) -> Option<SlotKind> {
    let wide = Format { component: Component::Uint32, count: 4 };
    Some(match (resource, inner) {
        (None, _) => SlotKind::TargetHeight,
        (Some(ResourceKind::TexelBuffer(format)), TypeInner::Struct { .. }) => {
            return (format == wide).then_some(SlotKind::Storage);
        }
        (_, TypeInner::Struct { span, .. }) => SlotKind::Block { size: *span },
        (_, TypeInner::Sampler { comparison }) => SlotKind::Sampler { comparison: *comparison },
        (Some(resource), TypeInner::Image { dim, arrayed: false, class }) => {
            let content = match class {
                ImageClass::Sampled { kind: ScalarKind::Float, multi: false } => Content::Float,
                ImageClass::Sampled { kind: ScalarKind::Sint, multi: false } => Content::Sint,
                ImageClass::Sampled { kind: ScalarKind::Uint, multi: false } => Content::Uint,
                ImageClass::Depth { multi: false } => Content::Depth,
                _ => return None,
            };
            match (resource, dim) {
                (ResourceKind::TexelBuffer(format), _) if content == content_of(format) => SlotKind::Texels(format),
                (ResourceKind::Texture | ResourceKind::InputAttachment, ImageDimension::D2) => SlotKind::Image { cube: false, content },
                (ResourceKind::Texture, ImageDimension::Cube) => SlotKind::Image { cube: true, content },
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn content_of(format: Format) -> Content {
    match format.component {
        Component::Uint8 | Component::Uint16 | Component::Uint32 => Content::Uint,
        Component::Sint8 | Component::Sint16 | Component::Sint32 => Content::Sint,
        _ => Content::Float,
    }
}

type Locations = BTreeMap<u32, TypeInner>;

/// What the entry point receives by location.
fn read(module: &naga::Module) -> Locations {
    let arguments = &module.entry_points[0].function.arguments;
    arguments.iter().filter_map(|a| located(module, a.binding.as_ref(), a.ty)).collect()
}

/// What the entry point gives by location.
fn written(module: &naga::Module) -> Locations {
    let Some(result) = &module.entry_points[0].function.result else { return Locations::new() };
    match &module.types[result.ty].inner {
        TypeInner::Struct { members, .. } => {
            members.iter().filter_map(|m| located(module, m.binding.as_ref(), m.ty)).collect()
        }
        _ => located(module, result.binding.as_ref(), result.ty).into_iter().collect(),
    }
}

fn located(module: &naga::Module, binding: Option<&Binding>, ty: naga::Handle<naga::Type>) -> Option<(u32, TypeInner)> {
    let Some(Binding::Location { location, .. }) = binding else { return None };
    Some((*location, module.types[ty].inner.clone()))
}
