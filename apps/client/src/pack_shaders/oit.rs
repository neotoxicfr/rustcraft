//! Improved transparency by the shaders of packs. While the option is on, what blends is drawn three times instead of
//! once, with the same vertices, the same values and the same images: each time by a pipeline of its own, into the
//! images of that stage (`crate::oit`).

use super::pipelines::FamilyPipelines;
use crate::oit::Stage;

/// What the names of the three pipelines of a drawing start with, before its own name.
pub(super) fn prefix(stage: Stage) -> &'static str {
    match stage {
        Stage::Bounds => "oit_depth_bounds",
        Stage::Trans => "oit_transmittance",
        Stage::Accum => "oit_accumulate",
    }
}

/// Gives each pipeline of a family those that stand in for it in the stages. A card that cannot blend the bounds has
/// none of these, nor the option.
pub(super) fn link(pipelines: &FamilyPipelines) {
    for (name, pipeline) in pipelines {
        let of = |stage| pipelines.get(&format!("{}_{name}", prefix(stage))).cloned();
        if let [Some(bounds), Some(transmittance), Some(accumulation)] = Stage::ALL.map(of) {
            _ = pipeline.stages.set([bounds, transmittance, accumulation]);
        }
    }
}

/// What the stages read of the ones before.
#[derive(Clone, Debug)]
pub(crate) struct StageImages {
    /// Of the depths, once culled.
    pub bounds: wgpu::TextureView,
    pub coefficients: [wgpu::TextureView; 2],
}

impl StageImages {
    /// Image that the programs know under `name`.
    pub(super) fn named(&self, name: &str) -> Option<&wgpu::TextureView> {
        match name {
            "DepthBoundsSampler" => Some(&self.bounds),
            "Bins0" => Some(&self.coefficients[0]),
            "Bins1" => Some(&self.coefficients[1]),
            _ => None,
        }
    }
}
