// Improved transparency (option "improvedTransparency"): common functions, appended to the
// shader of a translucent family for its three stages (docs/specs/oit.md). `oit.rs` follows them
// with one layout of the depth bounds (`oit_bounds_compact.wgsl` or `oit_bounds_rgba.wgsl`), chosen
// by a switch. Group 3: 0 = projection coefficients, 1 = depth bounds, 2 and 3 = absorbance bins
// (RGBA16F).
//
// "Bounds" stage: nearest and farthest depth, nearest opaque depth, blended with MAX.
// "Transmittance" stage: absorbance of what is in front of 8 depths between the bounds, added into
// two targets.
// "Accumulation" stage: premultiplied colour × transmittance in front of the fragment.

struct OitParams {
    // x = P[2][2], y = P[3][2] of the world projection (reversed depth [0, 1]).
    depth: vec4<f32>,
};

@group(3) @binding(0) var<uniform> oit_params: OitParams;
@group(3) @binding(1) var oit_bounds: texture_2d<f32>;
@group(3) @binding(2) var oit_coeff0: texture_2d<f32>;
@group(3) @binding(3) var oit_coeff1: texture_2d<f32>;

const OIT_BINS: i32 = 8;
const OIT_OPAQUE_ALPHA: f32 = 0.99;
const OIT_PRECISE_DEPTH: f32 = 10.0;
const OIT_COARSE_BINS: i32 = 2;

struct OitCoeffs {
    @location(0) c0: vec4<f32>,
    @location(1) c1: vec4<f32>,
};

// Distance (blocks) of a device depth.
fn oit_linear(d: f32) -> f32 {
    return oit_params.depth.y / (d + oit_params.depth.x);
}

fn oit_absorbance(t: f32) -> f32 {
    return clamp(-log(max(t, 0.0001)), 0.0, 4.0);
}

fn oit_transmittance_of(a: f32) -> f32 {
    return clamp(exp(-a), 0.0001, 1.0);
}

// Fragment depth brought into [0, 1] between the pixel's bounds; beyond a 13.3-block
// range, the first 6 bins cover the first 10 blocks.
fn oit_normalize(frag: vec4<f32>) -> f32 {
    let near_far = oit_near_far(vec2<i32>(frag.xy));
    let near = near_far.x;
    let far = near_far.y;
    let lin = oit_linear(frag.z);
    let range = max(far - near, 0.0001);
    let within = clamp(lin - near, 0.0, range);
    let fine = f32(OIT_BINS - OIT_COARSE_BINS) / f32(OIT_BINS);
    let fine_range = fine * range;
    if fine_range <= OIT_PRECISE_DEPTH {
        return within / range;
    } else if within <= OIT_PRECISE_DEPTH {
        return (within / OIT_PRECISE_DEPTH) * fine;
    }
    return fine + ((within - OIT_PRECISE_DEPTH) / (range - OIT_PRECISE_DEPTH)) * (1.0 - fine);
}

// Share of a surface at `bins` (depth counted in bins) that each bin holds: all of it behind the surface,
// what is left of its own bin there, nothing in front. Bins 0-3, then 4-7.
fn oit_bins_behind(bins: f32) -> OitCoeffs {
    let first = vec4<f32>(1.0, 2.0, 3.0, 4.0) - bins;
    return OitCoeffs(clamp(first, vec4<f32>(0.0), vec4<f32>(1.0)), clamp(first + 4.0, vec4<f32>(0.0), vec4<f32>(1.0)));
}

// "Transmittance" stage: what a fragment of transmittance `t` adds to the bins.
fn oit_add_transmittance(frag: vec4<f32>, t: f32) -> OitCoeffs {
    let absorbance = oit_absorbance(t);
    let behind = oit_bins_behind(oit_normalize(frag) * f32(OIT_BINS - 1));
    return OitCoeffs(behind.c0 * absorbance, behind.c1 * absorbance);
}

// Bin `bin` (0 to 7) of those held by `low` and `high`; 0 for -1.
fn oit_bin(low: vec4<f32>, high: vec4<f32>, bin: i32) -> f32 {
    let ranks = vec4<i32>(0, 1, 2, 3);
    let found = select(vec4<f32>(0.0), low, ranks == vec4<i32>(bin)) + select(vec4<f32>(0.0), high, ranks == vec4<i32>(bin - 4));
    return found.x + found.y + found.z + found.w;
}

// Absorbance in front of the normalised depth `original`, the fragment's own (`current`) removed: between
// that of its bin and that of the bin before.
fn oit_sample_absorbance(low: vec4<f32>, high: vec4<f32>, original: f32, current: f32) -> f32 {
    if high.w == 0.0 {
        return 0.0;
    }
    let bins = original * f32(OIT_BINS - 1);
    let within = fract(bins);
    let bin = clamp(i32(floor(bins)), 0, OIT_BINS - 1);
    let here = oit_bin(low, high, bin) - current * (1.0 - within);
    let before = oit_bin(low, high, bin - 1);
    return mix(before, here, select(within, 1.0, bins >= f32(OIT_BINS)));
}

fn oit_sample_transmittance(pos: vec2<i32>, depth: f32, current: f32) -> f32 {
    let low = textureLoad(oit_coeff0, pos, 0);
    let high = textureLoad(oit_coeff1, pos, 0);
    return oit_transmittance_of(oit_sample_absorbance(low, high, depth, oit_absorbance(current)));
}

// "Accumulation" stage: premultiplied colour attenuated by what is in front; additive
// surfaces occlude nothing (own transmittance 1, accumulated alpha zero).
fn oit_accumulate(frag: vec4<f32>, color: vec4<f32>, additive: bool) -> vec4<f32> {
    var t = 1.0 - color.a;
    var accum_alpha = color.a;
    if additive {
        t = 1.0;
        accum_alpha = 0.0;
    }
    let s = oit_sample_transmittance(vec2<i32>(frag.xy), oit_normalize(frag), t);
    return vec4<f32>(color.rgb * color.a, accum_alpha) * s;
}
