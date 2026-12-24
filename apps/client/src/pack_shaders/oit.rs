//! Improved transparency by the shaders of packs. While the option is on, what blends is drawn three times instead of
//! once, with the same vertices, the same values and the same images: each time by a pipeline of its own, into the
//! images of that stage (`crate::oit`).

use super::pipelines::FamilyPipelines;
use crate::oit::Stage;

/// What the names of the three pipelines of a drawing end with; `None`: the option changes nothing to it.
pub(super) fn in_stages(pipeline: &str) -> Option<&str> {
    Some(match pipeline {
        "translucent_terrain" => "terrain",
        "translucent_terrain_multidraw" => "terrain_multidraw",
        "entity_translucent" => "entity",
        "entity_translucent_cull" => "entity_cull",
        "entity_translucent_emissive" => "entity_emissive",
        "item_translucent" => "item",
        "item_translucent_glint" => "item_glint",
        "item_translucent_glint_special" => "item_glint_special",
        "beacon_beam_translucent" => "beacon_beam",
        "translucent_particle" => "particle",
        // The game has stages for the second one too, but only draws with it what goes with the solids.
        "lines_translucent_no_depth_write" | "lines_depth_bias" => "lines_translucent",
        "breeze_wind"
        | "clouds"
        | "crumbling"
        | "debug_filled_box"
        | "debug_points"
        | "debug_quads"
        | "debug_triangle_fan"
        | "dragon_rays"
        | "energy_swirl"
        | "entity_shadow"
        | "eyes"
        | "flat_clouds"
        | "lightning"
        | "text"
        | "text_grayscale"
        | "text_grayscale_polygon_offset"
        | "text_polygon_offset"
        | "translucent_block"
        | "weather"
        | "world_border" => pipeline,
        _ => return None,
    })
}

/// First part of these names.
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
        let Some(kind) = in_stages(name) else { continue };
        let of = |stage| pipelines.get(&format!("{}_{kind}", prefix(stage))).cloned();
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
            "Coeff0" => Some(&self.coefficients[0]),
            "Coeff1" => Some(&self.coefficients[1]),
            _ => None,
        }
    }
}
