//! What the game makes of a screen effect besides its programs: the images it asks for, the passes it really runs, the
//! pipeline of each.

use std::collections::{BTreeMap, BTreeSet};

use rc_data::shader_table::{ColorTarget, Component, Format, Pipeline, Resource, ResourceKind, Topology};

use crate::{Chain, InputSource, Pass};

/// Image of the game that holds the frame.
pub const FRAME: &str = "minecraft:main";
/// Uniform block given to every pass: values of the frame.
pub const FRAME_BLOCK: &str = "Globals";
/// Uniform block given to every pass: size of its output, then of each of its inputs.
pub const SIZES_BLOCK: &str = "SamplerInfo";

impl Chain {
    /// Images its passes name and that it does not declare: the game has to give them.
    pub fn images_of_the_game(&self) -> BTreeSet<&str> {
        self.passes.iter().flat_map(Pass::images).filter(|id| !self.targets.contains_key(*id)).collect()
    }

    /// Ranks of the passes the game runs, in their order. It drops those whose result reaches neither an image of the
    /// game nor one kept for the next frame.
    pub fn passes_run(&self) -> BTreeSet<usize> {
        // Pass that made the present content of each image, and the ones each pass relies on: always earlier ones.
        let mut made_by: BTreeMap<&str, usize> = BTreeMap::new();
        let mut relies_on: Vec<Vec<usize>> = Vec::new();
        for (rank, pass) in self.passes.iter().enumerate() {
            relies_on.push(pass.images().filter_map(|id| made_by.get(id).copied()).collect());
            made_by.insert(&pass.output, rank);
        }
        let lasts = |id: &str| self.targets.get(id).is_none_or(|target| target.persistent);
        let mut run: BTreeSet<usize> = made_by.iter().filter(|(id, _)| lasts(id)).map(|(_, rank)| *rank).collect();
        for rank in (0..self.passes.len()).rev() {
            if run.contains(&rank) {
                run.extend(&relies_on[rank]);
            }
        }
        run
    }
}

impl Pass {
    /// Every image it reads, then the one it draws into, whose former content it keeps.
    pub fn images(&self) -> impl Iterator<Item = &str> {
        let read = self.inputs.iter().filter_map(|input| match &input.source {
            InputSource::Target { id, .. } => Some(id.as_str()),
            InputSource::Texture { .. } => None,
        });
        read.chain([self.output.as_str()])
    }

    /// Pipeline `name` of the pass: three vertices without data, over the whole output, nothing blended. `Err`: two of
    /// its resources have the same name, which the game refuses before it compiles anything.
    pub fn pipeline(&self, name: &str) -> Result<Pipeline, String> {
        let block = |name: &str| Resource { name: name.to_owned(), kind: ResourceKind::UniformBlock };
        let image = |sampler: &str| Resource { name: resource_of(sampler), kind: ResourceKind::Texture };
        let mut resources = vec![block(FRAME_BLOCK), block(SIZES_BLOCK)];
        resources.extend(self.uniforms.keys().map(|name| block(name)));
        resources.extend(self.inputs.iter().map(|input| image(&input.sampler)));
        resources.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some(twice) = resources.windows(2).find(|pair| pair[0].name == pair[1].name) {
            return Err(format!("{name}: two resources named {}", twice[0].name));
        }
        let format = Format { component: Component::Unorm8, count: 4 };
        Ok(Pipeline {
            name: name.to_owned(),
            required: true,
            vertex: self.vertex.clone(),
            fragment: self.fragment.clone(),
            defines: Vec::new(),
            resources,
            vertex_buffers: Vec::new(),
            targets: vec![Some(ColorTarget { format, blend: None, write_mask: 0b1111 })],
            depth: None,
            cull: true,
            wireframe: false,
            topology: Topology::Triangles,
            push_constants: 0,
        })
    }
}

/// Name in the programs of the image an input gives.
pub fn resource_of(sampler: &str) -> String {
    format!("{sampler}Sampler")
}
