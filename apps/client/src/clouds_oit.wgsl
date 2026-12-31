// Clouds, improved transparency (continuation of oit.wgsl): drawn once into an image of their own with their depth
// (`render/backdrop.rs`), which is put at each stage where they are: only the nearest face of a cloud counts.

@group(2) @binding(1) var clouds: texture_2d<f32>;
@group(2) @binding(2) var clouds_depth: texture_depth_2d;

@vertex
fn vs_clouds(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u)) * 2.0 - 1.0, 0.0, 1.0);
}

struct Cloud {
    color: vec4<f32>,
    // The pixel at the depth of the cloud.
    frag: vec4<f32>,
};

// The image holds the colour blended over nothing: already multiplied by the alpha.
fn cloud_at(frag: vec4<f32>) -> Cloud {
    let at = vec2<i32>(frag.xy);
    let c = textureLoad(clouds, at, 0);
    if c.a <= 0.0 {
        discard;
    }
    return Cloud(vec4<f32>(c.rgb / c.a, c.a), vec4<f32>(frag.xy, textureLoad(clouds_depth, at, 0), 1.0));
}

struct CloudCoeffs {
    @location(0) c0: vec4<f32>,
    @location(1) c1: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

struct CloudAccum {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_cloud_bounds(@builtin(position) frag: vec4<f32>) -> OitBoundsAt {
    let c = cloud_at(frag);
    return oit_bounds_at(oit_depth_bounds(c.frag, c.color.a), c.frag.z);
}

@fragment
fn fs_cloud_trans(@builtin(position) frag: vec4<f32>) -> CloudCoeffs {
    let c = cloud_at(frag);
    let added = oit_add_transmittance(c.frag, 1.0 - c.color.a);
    return CloudCoeffs(added.c0, added.c1, c.frag.z);
}

@fragment
fn fs_cloud_accum(@builtin(position) frag: vec4<f32>) -> CloudAccum {
    let c = cloud_at(frag);
    return CloudAccum(oit_accumulate(c.frag, c.color, false), c.frag.z);
}
