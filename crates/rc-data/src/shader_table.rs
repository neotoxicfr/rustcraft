//! Render pipelines of the game: what it expects of each pair of shaders a resource pack may replace
//! (defines, resources, vertex layout, outputs, fixed state). Nothing of it is in the repository: the
//! player's installation is asked the first time a pack needs it (`PipelineExtractor.java`, a few
//! seconds), the answer stays in the cache. The ordinary preparation never does it.

use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use crate::bin::R;
use crate::prepare::{Install, absolute, cache_root, client_classpath, fnv_sources, locate, run_java};
use crate::{Error, Result};

const PIPELINE_EXTRACTOR_SRC: &str = include_str!("../../../tools/extractor/PipelineExtractor.java");

/// Every pipeline of a version of the game, sorted by name.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderTable {
    pub pipelines: Vec<Pipeline>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    /// Identifier, as in the game's error messages.
    pub name: String,
    /// A required pipeline that does not build makes the whole resource reload fail; an optional one is only logged.
    pub required: bool,
    /// Program identifiers (`minecraft:core/…`): file `shaders/….vsh` and `shaders/….fsh`.
    pub vertex: String,
    pub fragment: String,
    /// `#define` lines given to both programs, in order; `None`: name alone.
    pub defines: Vec<(String, Option<String>)>,
    /// Sorted by name: the programs are linked to them by name.
    pub resources: Vec<Resource>,
    pub vertex_buffers: Vec<VertexBuffer>,
    /// Colour outputs, by location; `None`: location not used.
    pub targets: Vec<Option<ColorTarget>>,
    pub depth: Option<Depth>,
    /// Back faces are not drawn.
    pub cull: bool,
    pub wireframe: bool,
    pub topology: Topology,
    /// Size in bytes of the block of pushed constants.
    pub push_constants: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    pub name: String,
    pub kind: ResourceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    /// Image and its sampler, under a single name.
    Texture,
    UniformBlock,
    /// Buffer read as an image of one dimension.
    TexelBuffer(Format),
}

#[derive(Debug, Clone, PartialEq)]
pub struct VertexBuffer {
    pub slot: u32,
    /// Bytes from one element to the next.
    pub stride: u32,
    /// 0: one element per vertex; n: one for every n instances.
    pub step_rate: u32,
    pub attributes: Vec<Attribute>,
}

/// Linked by name to an input of the vertex program. The same name several times in a row: the
/// following locations (columns of a matrix).
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub offset: u32,
    pub format: Format,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub component: Component,
    pub count: u8,
}

impl Format {
    /// Bytes of one element.
    pub fn size(self) -> u32 {
        let component = match self.component {
            Component::Unorm8 | Component::Snorm8 | Component::Uint8 | Component::Sint8 => 1,
            Component::Unorm16 | Component::Snorm16 | Component::Uint16 | Component::Sint16 | Component::Float16 => 2,
            Component::Uint32 | Component::Sint32 | Component::Float32 => 4,
        };
        component * u32::from(self.count)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTarget {
    pub format: Format,
    pub blend: Option<Blend>,
    /// Channels written: 1 red, 2 green, 4 blue, 8 alpha.
    pub write_mask: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blend {
    pub color: BlendEquation,
    pub alpha: BlendEquation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlendEquation {
    pub source: BlendFactor,
    pub destination: BlendFactor,
    pub op: BlendOp,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Depth {
    pub compare: Compare,
    pub write: bool,
    pub bias_slope: f32,
    pub bias_constant: f32,
}

/// Constants of the game, by the name the extractor writes. Another version may bring new ones: refused
/// by name rather than taken for a neighbour.
macro_rules! constants {
    ($($(#[$doc:meta])* $kind:ident { $($value:ident = $text:literal),+ $(,)? })+) => { $(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $kind { $($value),+ }

        impl $kind {
            fn read(r: &mut R<'_>) -> Result<Self> {
                match r.str()?.as_str() {
                    $($text => Ok(Self::$value),)+
                    other => Err(unknown(other)),
                }
            }

            #[cfg(test)]
            const ALL: &[(Self, &str)] = &[$((Self::$value, $text)),+];
        }
    )+ };
}

constants! {
    Component {
        Unorm8 = "UNORM_8", Snorm8 = "SNORM_8", Uint8 = "UINT_8", Sint8 = "SINT_8",
        Unorm16 = "UNORM_16", Snorm16 = "SNORM_16", Uint16 = "UINT_16", Sint16 = "SINT_16", Float16 = "FLOAT_16",
        Uint32 = "UINT_32", Sint32 = "SINT_32", Float32 = "FLOAT_32",
    }
    BlendFactor {
        Zero = "ZERO", One = "ONE",
        SrcColor = "SRC_COLOR", OneMinusSrcColor = "ONE_MINUS_SRC_COLOR",
        SrcAlpha = "SRC_ALPHA", OneMinusSrcAlpha = "ONE_MINUS_SRC_ALPHA", SrcAlphaSaturate = "SRC_ALPHA_SATURATE",
        DstColor = "DST_COLOR", OneMinusDstColor = "ONE_MINUS_DST_COLOR",
        DstAlpha = "DST_ALPHA", OneMinusDstAlpha = "ONE_MINUS_DST_ALPHA",
        ConstantColor = "CONSTANT_COLOR", OneMinusConstantColor = "ONE_MINUS_CONSTANT_COLOR",
        ConstantAlpha = "CONSTANT_ALPHA", OneMinusConstantAlpha = "ONE_MINUS_CONSTANT_ALPHA",
    }
    BlendOp {
        Add = "ADD", Subtract = "SUBTRACT", ReverseSubtract = "REVERSE_SUBTRACT", Min = "MIN", Max = "MAX",
    }
    Compare {
        Always = "ALWAYS_PASS", Never = "NEVER_PASS", Equal = "EQUAL", NotEqual = "NOT_EQUAL",
        Less = "LESS_THAN", LessEqual = "LESS_THAN_OR_EQUAL",
        Greater = "GREATER_THAN", GreaterEqual = "GREATER_THAN_OR_EQUAL",
    }
    /// Drawn as triangles with 4 vertices each: `Quads` (indices 0 1 2 2 3 0) and `Lines`, thick lines
    /// (indices 0 1 2 3 2 1). The others use their vertices in order.
    Topology {
        Lines = "LINES", DebugLines = "DEBUG_LINES", DebugLineStrip = "DEBUG_LINE_STRIP", Points = "POINTS",
        Triangles = "TRIANGLES", TriangleStrip = "TRIANGLE_STRIP", TriangleFan = "TRIANGLE_FAN", Quads = "QUADS",
    }
}

fn unknown(constant: &str) -> Error {
    Error::Format(format!("render pipelines: unknown constant {constant}"))
}

/// Pipelines of an installed version: from the cache, otherwise by asking the game (a few seconds,
/// once per version).
pub fn shader_table(version: &str) -> Result<ShaderTable> {
    let dir = cache_root().join(version);
    load_or_extract(&dir, version, PIPELINE_EXTRACTOR_SRC, || extract(&locate(version)?, &dir))
}

/// `shader_pipelines.bin`: fingerprint of the version and the extractor `source`, then its output.
fn load_or_extract(
    dir: &Path,
    version: &str,
    source: &str,
    extract: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<ShaderTable> {
    // Several callers at once: the first one extracts, the others read its file.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let path = dir.join("shader_pipelines.bin");
    let fingerprint = fnv_sources(&[version, source]).to_le_bytes();
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(body) = bytes.strip_prefix(&fingerprint)
        && let Ok(table) = decode(body, version)
    {
        return Ok(table);
    }
    let body = extract()?;
    let table = decode(&body, version)?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let tmp = dir.join(format!("shader_pipelines-{}.tmp", std::process::id()));
    std::fs::write(&tmp, [&fingerprint[..], &body].concat()).map_err(|e| Error::io(&tmp, e))?;
    std::fs::rename(&tmp, &path).map_err(|e| Error::io(&path, e))?;
    Ok(table)
}

/// Runs the extractor in a folder of `dir` of its own (two clients may do it at once), removed afterwards.
fn extract(install: &Install, dir: &Path) -> Result<Vec<u8>> {
    let java = install.java.as_deref().ok_or_else(|| Error::Missing("launcher's Java not found".into()))?;
    let cp = client_classpath(install)
        .ok_or_else(|| Error::Missing(format!("version {}: files of the game missing", install.version)))?;
    let cp = std::env::join_paths(&cp).map_err(|e| Error::Format(e.to_string()))?;
    let work = absolute(&dir.join(format!("shader_pipelines-{}", std::process::id())))?;
    std::fs::create_dir_all(&work).map_err(|e| Error::io(&work, e))?;
    let (src, out) = (work.join("PipelineExtractor.java"), work.join("pipelines.bin"));
    let body = std::fs::write(&src, PIPELINE_EXTRACTOR_SRC)
        .map_err(|e| Error::io(&src, e))
        .and_then(|()| {
            run_java(Command::new(absolute(java)?).current_dir(&work).arg("-cp").arg(cp).arg(&src).arg(&out))
        })
        .and_then(|()| std::fs::read(&out).map_err(|e| Error::io(&out, e)));
    let _ = std::fs::remove_dir_all(&work);
    body
}

/// Output of the extractor, which writes the fields in this order.
fn decode(body: &[u8], version: &str) -> Result<ShaderTable> {
    let r = &mut R::new(body);
    let found = r.str()?;
    if found != version {
        return Err(Error::Format(format!("render pipelines of {found} instead of {version}")));
    }
    let table = ShaderTable { pipelines: list(r, pipeline)? };
    if !r.at_end() {
        return Err(Error::Format("render pipelines: data left over".into()));
    }
    Ok(table)
}

fn list<T>(r: &mut R<'_>, mut one: impl FnMut(&mut R<'_>) -> Result<T>) -> Result<Vec<T>> {
    (0..r.len()?).map(|_| one(r)).collect()
}

fn flag(r: &mut R<'_>) -> Result<bool> {
    Ok(r.u8()? != 0)
}

fn optional<T>(r: &mut R<'_>, one: impl FnOnce(&mut R<'_>) -> Result<T>) -> Result<Option<T>> {
    if flag(r)? { one(r).map(Some) } else { Ok(None) }
}

fn pipeline(r: &mut R<'_>) -> Result<Pipeline> {
    Ok(Pipeline {
        name: r.str()?,
        required: flag(r)?,
        vertex: r.str()?,
        fragment: r.str()?,
        defines: list(r, |r| Ok((r.str()?, optional(r, |r| r.str())?)))?,
        resources: list(r, |r| Ok(Resource { name: r.str()?, kind: resource_kind(r)? }))?,
        vertex_buffers: list(r, |r| {
            Ok(VertexBuffer {
                slot: r.u32()?,
                stride: r.u32()?,
                step_rate: r.u32()?,
                attributes: list(r, |r| Ok(Attribute { name: r.str()?, offset: r.u32()?, format: format(r)? }))?,
            })
        })?,
        targets: list(r, |r| {
            optional(r, |r| {
                Ok(ColorTarget {
                    format: format(r)?,
                    blend: optional(r, |r| Ok(Blend { color: equation(r)?, alpha: equation(r)? }))?,
                    write_mask: r.u8()?,
                })
            })
        })?,
        depth: optional(r, |r| {
            Ok(Depth { compare: Compare::read(r)?, write: flag(r)?, bias_slope: r.f32()?, bias_constant: r.f32()? })
        })?,
        cull: flag(r)?,
        wireframe: flag(r)?,
        topology: Topology::read(r)?,
        push_constants: r.u32()?,
    })
}

fn resource_kind(r: &mut R<'_>) -> Result<ResourceKind> {
    match r.str()?.as_str() {
        "COMBINED_IMAGE_SAMPLER" => Ok(ResourceKind::Texture),
        "UNIFORM_BUFFER" => Ok(ResourceKind::UniformBlock),
        "TEXEL_BUFFER" => Ok(ResourceKind::TexelBuffer(format(r)?)),
        other => Err(unknown(other)),
    }
}

fn format(r: &mut R<'_>) -> Result<Format> {
    Ok(Format { component: Component::read(r)?, count: r.u8()? })
}

fn equation(r: &mut R<'_>) -> Result<BlendEquation> {
    Ok(BlendEquation { source: BlendFactor::read(r)?, destination: BlendFactor::read(r)?, op: BlendOp::read(r)? })
}

#[cfg(test)]
#[path = "shader_table_tests.rs"]
mod tests;
