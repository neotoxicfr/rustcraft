//! The game's checks between two compiled programs and the pipeline that joins them, in its order.

use hashbrown::HashMap;
use rc_data::shader_table::{Attribute, Component, Pipeline, ResourceKind, VertexBuffer};

use crate::reflect::{Base, DIMENSION_1D, DIMENSION_3D, DIMENSION_BUFFER, Interface, Kind, Module};

/// `Err`: reason of the refusal. What the fragment program writes is never checked.
pub(crate) fn link(pipeline: &Pipeline, vertex: &Module, fragment: &Module) -> Result<(), String> {
    attributes(pipeline, &vertex.inputs)?;
    varyings(&vertex.outputs, &fragment.inputs)?;
    resources(pipeline, vertex, fragment)?;
    for (stage, module) in [("vertex", vertex), ("fragment", fragment)] {
        // The game compares sizes. No pipeline of this version pushes constants: any block is too large.
        if module.pushed > 1 || (module.pushed == 1 && pipeline.push_constants == 0) {
            return Err(format!("{stage} program: pushed constants the pipeline does not have"));
        }
    }
    Ok(())
}

/// Location that each piece of vertex data feeds, with its buffer; `inputs`: location of an input of the vertex program,
/// by name. Data that no input asks for is ignored.
pub(crate) fn fed(
    pipeline: &Pipeline,
    inputs: impl Fn(&str) -> Option<u32>,
) -> HashMap<u32, (&VertexBuffer, &Attribute)> {
    let mut fed = HashMap::new();
    // Several times the same name in a row: the following locations, even from one buffer to the next.
    let mut previous: Option<(&str, u32)> = None;
    for (buffer, attribute) in pipeline.vertex_buffers.iter().flat_map(|b| b.attributes.iter().map(move |a| (b, a))) {
        let Some(input) = inputs(&attribute.name) else { continue };
        let location = match previous {
            Some((name, location)) if name == attribute.name => location + 1,
            _ => input,
        };
        fed.insert(location, (buffer, attribute));
        previous = Some((&attribute.name, location));
    }
    fed
}

/// Vertex data against the inputs of the vertex program.
fn attributes(pipeline: &Pipeline, inputs: &[Interface]) -> Result<(), String> {
    let fed = fed(pipeline, |name| inputs.iter().find(|input| input.name == name).map(|input| input.location));
    for input in inputs {
        let name = &input.name;
        no_component(input)?;
        let (_, Attribute { format, .. }) =
            fed.get(&input.location).ok_or_else(|| format!("attribute {name}: not in the vertex data"))?;
        let given = match format.component {
            Component::Uint8 | Component::Uint16 | Component::Uint32 => Base::Int { bits: 32, signed: false },
            Component::Sint8 | Component::Sint16 | Component::Sint32 => Base::Int { bits: 32, signed: true },
            Component::Unorm8 | Component::Snorm8 | Component::Unorm16 | Component::Snorm16 => Base::Float { bits: 32 },
            Component::Float16 | Component::Float32 => Base::Float { bits: 32 },
        };
        if input.base != given {
            return Err(format!("attribute {name}: {:?} instead of {given:?}", input.base));
        }
        if input.components > u32::from(format.count) {
            return Err(format!("attribute {name}: {} components, the data has {}", input.components, format.count));
        }
    }
    Ok(())
}

/// Outputs of the vertex program against the inputs of the fragment program, by location. An output that nobody
/// reads is accepted.
fn varyings(outputs: &[Interface], inputs: &[Interface]) -> Result<(), String> {
    let (outputs, inputs) = (slots(outputs)?, slots(inputs)?);
    for (location, input) in inputs {
        let name = &input.name;
        let Some((_, output)) = outputs.iter().rfind(|(l, _)| *l == location) else {
            return Err(format!("input {name} of the fragment program: no output at location {location}"));
        };
        for (what, same) in [
            ("type", output.base == input.base),
            ("number of components", output.components == input.components),
            ("flat interpolation", output.flat == input.flat),
        ] {
            if !same {
                return Err(format!("location {location}: {what} of {} and {name} differ", output.name));
            }
        }
    }
    Ok(())
}

/// Every location the variables take.
fn slots(variables: &[Interface]) -> Result<Vec<(u32, &Interface)>, String> {
    let mut out = Vec::new();
    for variable in variables {
        no_component(variable)?;
        if matches!(variable.base, Base::Struct | Base::Int { bits: 64, .. } | Base::Float { bits: 64 }) {
            return Err(format!("{}: {:?} between the two programs", variable.name, variable.base));
        }
        out.extend((0..variable.slots).map(|i| (variable.location.wrapping_add(i), variable)));
    }
    Ok(out)
}

fn no_component(variable: &Interface) -> Result<(), String> {
    if variable.component == 0 { Ok(()) } else { Err(format!("{}: component chosen by the program", variable.name)) }
}

/// Everything the programs declare, used or not, against the resources of the pipeline.
fn resources(pipeline: &Pipeline, vertex: &Module, fragment: &Module) -> Result<(), String> {
    let mut seen: HashMap<&str, Kind> = HashMap::new();
    for resource in vertex.resources.iter().chain(&fragment.resources) {
        let name = resource.name.as_str();
        let given =
            pipeline.resources.iter().find(|r| r.name == name).ok_or_else(|| format!("{name}: unknown resource"))?;
        if *seen.entry(name).or_insert(resource.kind) != resource.kind {
            return Err(format!("{name}: not the same resource in the two programs"));
        }
        let fits = match resource.kind {
            Kind::Block => given.kind == ResourceKind::UniformBlock,
            Kind::Texture(DIMENSION_1D | DIMENSION_3D) | Kind::Unsupported => false,
            Kind::Texture(DIMENSION_BUFFER) => matches!(given.kind, ResourceKind::TexelBuffer(_)),
            Kind::Texture(_) => given.kind == ResourceKind::Texture,
            Kind::Attachment(_) => given.kind == ResourceKind::InputAttachment,
        };
        if !fits {
            return Err(format!("{name}: {:?} instead of {:?}", resource.kind, given.kind));
        }
        if let Kind::Attachment(index) = resource.kind {
            let index = index.ok_or_else(|| format!("{name}: no index of attachment"))?;
            if pipeline.inputs.get(index as usize) != Some(&true) {
                return Err(format!("{name}: the pass gives no attachment {index} to read"));
            }
        }
    }
    Ok(())
}
