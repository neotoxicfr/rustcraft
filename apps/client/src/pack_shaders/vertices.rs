//! Vertices as the programs of the game read them: the formats come from its pipelines, element by element, and the
//! numbers of the vertices go to the triangles in its order.

use rc_data::shader_table::{Component, Format, Pipeline, Topology};

/// A vertex with everything a format of the game may hold: each takes what it has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Vertex {
    pub position: [f32; 3],
    /// Red, green, blue, opacity.
    pub color: [u8; 4],
    pub uv: [f32; 2],
    /// Whiteness, then redness, of an entity that is hurt or about to blow up: column and row of the game's image.
    pub overlay: [i16; 2],
    /// Light of the blocks, then of the sky: 16 per level.
    pub light: [i16; 2],
    /// Second place in an image: the glint of an item that has its own.
    pub glint_uv: [f32; 2],
    pub normal: [f32; 3],
    /// In pixels.
    pub line_width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Element {
    Position,
    Color,
    Uv,
    Overlay,
    Light,
    GlintUv,
    Normal,
    LineWidth,
}

impl Element {
    /// `None`: a name or a format that the game does not have.
    fn named(name: &str, format: Format) -> Option<Element> {
        use Component::{Float32, Sint16, Snorm8, Unorm8};
        Some(match (name, format.component, format.count) {
            ("Position", Float32, 3) => Element::Position,
            ("Color", Unorm8, 4) => Element::Color,
            ("UV0", Float32, 2) => Element::Uv,
            ("UV1", Sint16, 2) => Element::Overlay,
            ("UV2", Sint16, 2) => Element::Light,
            ("UV3", Float32, 2) => Element::GlintUv,
            ("Normal", Snorm8, 4) => Element::Normal,
            ("LineWidth", Float32, 1) => Element::LineWidth,
            _ => return None,
        })
    }
}

/// Bytes of a vertex for a pipeline.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Layout {
    elements: Vec<(Element, usize)>,
    /// 0: the pipeline reads no vertex.
    pub stride: u32,
}

impl Layout {
    pub fn of(pipeline: &Pipeline) -> Result<Layout, String> {
        let Some(buffer) = pipeline.vertex_buffers.iter().find(|buffer| buffer.step_rate == 0) else {
            return Ok(Layout::default());
        };
        let element = |attribute: &rc_data::shader_table::Attribute| {
            let element = Element::named(&attribute.name, attribute.format);
            let element =
                element.ok_or_else(|| format!("vertex element {}: {:?}", attribute.name, attribute.format))?;
            Ok((element, attribute.offset as usize))
        };
        let elements = buffer.attributes.iter().map(element).collect::<Result<_, String>>()?;
        Ok(Layout { elements, stride: buffer.stride })
    }

    /// Adds the bytes of `vertex`; those that no element takes are zero.
    pub fn write(&self, bytes: &mut Vec<u8>, vertex: &Vertex) {
        let start = bytes.len();
        bytes.resize(start + self.stride as usize, 0);
        for (element, offset) in &self.elements {
            let mut put = |value: &[u8]| bytes[start + offset..][..value.len()].copy_from_slice(value);
            match element {
                Element::Position => put(bytemuck::bytes_of(&vertex.position)),
                Element::Color => put(&vertex.color),
                Element::Uv => put(bytemuck::bytes_of(&vertex.uv)),
                Element::Overlay => put(bytemuck::bytes_of(&vertex.overlay)),
                Element::Light => put(bytemuck::bytes_of(&vertex.light)),
                Element::GlintUv => put(bytemuck::bytes_of(&vertex.glint_uv)),
                // Cut towards zero, and nothing in the fourth byte.
                Element::Normal => put(&vertex.normal.map(|c| (c.clamp(-1.0, 1.0) * 127.0) as i8 as u8)),
                Element::LineWidth => put(bytemuck::bytes_of(&vertex.line_width)),
            }
        }
    }
}

/// How the vertices of a draw make triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    /// One after the other, without indices.
    Given,
    /// By four, a corner after the other.
    Quads,
    /// By four, each end of the line twice.
    Lines,
    /// Around the first one.
    Fan,
}

impl Order {
    pub const INDEXED: [Order; 3] = [Order::Quads, Order::Lines, Order::Fan];

    pub fn of(topology: Topology) -> (wgpu::PrimitiveTopology, Order) {
        use wgpu::PrimitiveTopology as To;
        match topology {
            Topology::Quads => (To::TriangleList, Order::Quads),
            Topology::Lines => (To::TriangleList, Order::Lines),
            // Not a kind of our cards: made with indices.
            Topology::TriangleFan => (To::TriangleList, Order::Fan),
            Topology::Triangles => (To::TriangleList, Order::Given),
            Topology::TriangleStrip => (To::TriangleStrip, Order::Given),
            Topology::DebugLines => (To::LineList, Order::Given),
            Topology::DebugLineStrip => (To::LineStrip, Order::Given),
            Topology::Points => (To::PointList, Order::Given),
        }
    }

    /// Indices for this number of vertices.
    pub fn count(self, vertices: u32) -> u32 {
        match self {
            Order::Given => vertices,
            Order::Quads | Order::Lines => vertices / 4 * 6,
            Order::Fan => vertices.saturating_sub(2) * 3,
        }
    }

    /// Those of a draw of `vertices`; a shorter draw takes the first ones.
    pub fn indices(self, vertices: u32) -> Vec<u32> {
        let by_four = |corners: [u32; 6]| (0..vertices / 4).flat_map(|n| corners.map(|c| n * 4 + c)).collect();
        match self {
            Order::Given => (0..vertices).collect(),
            Order::Quads => by_four([0, 1, 2, 2, 3, 0]),
            Order::Lines => by_four([0, 1, 2, 3, 2, 1]),
            // The game leaves the fans to the card, which starts each triangle by its own vertex, not by the common one.
            Order::Fan => (1..vertices.saturating_sub(1)).flat_map(|n| [n, n + 1, 0]).collect(),
        }
    }
}
