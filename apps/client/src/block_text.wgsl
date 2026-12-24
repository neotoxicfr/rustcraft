// Sign text (docs/specs/block-entities.md § 3): interface glyphs placed in the
// frame of a face (matrix per face), lightmap, terrain fog; polygon offset towards
// the camera (pipeline), translucent blend, depth written, back faces culled.

struct Camera {
    view_proj: mat4x4<f32>,
    origin: vec4<i32>,
    shade_a: vec4<f32>,
    shade_b: vec4<f32>,
    eye: vec4<f32>,
    fog_color: vec4<f32>,
    fog: vec4<f32>,
    fog_sky: vec4<f32>,
    sky_color: vec4<f32>,
    sky_view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(7) var lightmap: texture_2d<f32>;
@group(0) @binding(8) var lightmap_sampler: sampler;
@group(1) @binding(0) var glyphs: texture_2d_array<f32>;
@group(1) @binding(1) var nearest: sampler;
@group(1) @binding(2) var<storage, read> faces: array<mat4x4<f32>>;

// Bits of the mode: second stroke of a bold glyph; underline or strikethrough. The game puts them a hair in front of the
// glyphs: near the reader, the second strokes of the outline are over the first ones of the text.
const SECOND_STROKE: u32 = 0x20000u;
const LINE: u32 = 0x40000u;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // 0 = flat fill, otherwise glyph page + 1.
    @location(2) @interpolate(flat) mode: u32,
    @location(3) fogd: vec2<f32>,
};

// One instance per glyph (old path): corners (top-left, bottom-left, bottom-right, top-right) in
// font pixels in the frame of the face (y downwards, scale included in the matrix).
@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) face: u32,
    @location(1) light: u32,
    @location(2) rect: vec4<f32>,
    @location(3) skew: f32,
    @location(4) uvr: vec4<f32>,
    @location(5) color: vec4<f32>,
    @location(6) mode: u32,
) -> Out {
    return place(vi, face, light, rect, skew, uvr, color, mode);
}

// Glyph of the shared pool (`RUSTCRAFT_OPT_SIGN_TEXT_GLYPH_POOL`): same fields, aligned to 16 bytes.
struct PooledGlyph {
    rect: vec4<f32>,
    uv: vec4<f32>,
    skew: f32,
    color: u32,
    mode: u32,
    pad: u32,
};
@group(1) @binding(3) var<storage, read> pool: array<PooledGlyph>;

// One instance per face and pass: `count` glyphs of the pool from `first`; the glyph of a
// vertex is vi / 6, those past the count (faces shorter than the longest of the draw) are
// degenerate.
@vertex
fn vs_ref(
    @builtin(vertex_index) vi: u32,
    @location(0) face: u32,
    @location(1) light: u32,
    @location(2) first: u32,
    @location(3) count: u32,
) -> Out {
    let g = vi / 6u;
    if g >= count {
        var o: Out;
        o.pos = vec4<f32>(2.0, 2.0, 0.5, 1.0);
        return o;
    }
    let s = pool[first + g];
    return place(vi % 6u, face, light, s.rect, s.skew, s.uv, unpack4x8unorm(s.color), s.mode);
}

// Corner of vertex `v` (0 to 5) of a glyph quad drawn as two triangles 0-1-2 then 0-2-3.
//#if PACKED_SHADER_CONSTANTS
fn glyph_corner(v: u32) -> u32 {
    // One nibble per vertex, from vertex 0 (low bits) to vertex 5: an array literal indexed by
    // the vertex index may be copied into local memory for every vertex, a shift is not.
    return (0x320210u >> (v * 4u)) & 0xfu;
}
//#else
fn glyph_corner(v: u32) -> u32 {
    return array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u)[v];
}
//#endif

fn place(
    vi: u32,
    face: u32,
    light: u32,
    rect: vec4<f32>,
    skew: f32,
    uvr: vec4<f32>,
    color: vec4<f32>,
    mode: u32,
) -> Out {
    let k = glyph_corner(vi);
    let bottom = k == 1u || k == 2u;
    let right = k >= 2u;
    let x = select(rect.x, rect.y, right) + select(0.0, skew, bottom);
    let y = select(rect.z, rect.w, bottom);
    let z = select(select(0.0, 0.001, (mode & SECOND_STROKE) != 0u), 0.01, (mode & LINE) != 0u);
    let pos = (faces[face] * vec4<f32>(x, y, z, 1.0)).xyz;
    var o: Out;
    o.pos = cam.view_proj * vec4<f32>(pos, 1.0);
    o.uv = vec2<f32>(select(uvr.x, uvr.z, right), select(uvr.y, uvr.w, bottom));
    let luv = clamp(vec2<f32>(f32(light & 0xffu), f32((light >> 8u) & 0xffu)) / 256.0 + 1.0 / 32.0, vec2<f32>(1.0 / 32.0), vec2<f32>(31.0 / 32.0));
    o.color = vec4<f32>(color.rgb * textureSampleLevel(lightmap, lightmap_sampler, luv, 0.0).rgb, color.a);
    o.mode = mode;
    let d = pos - cam.eye.xyz;
    o.fogd = vec2<f32>(length(d), max(length(d.xz), abs(d.y)));
    return o;
}

fn linear_fog(d: f32, s: f32, e: f32) -> f32 {
    if d <= s { return 0.0; }
    if d >= e { return 1.0; }
    return (d - s) / (e - s);
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    var c = i.color;
    if i.mode != 0u {
        c = textureSampleLevel(glyphs, nearest, i.uv, (i.mode & 0xffffu) - 1u, 0.0) * c;
    }
    if c.a < 0.1 {
        discard;
    }
    let v = max(linear_fog(i.fogd.x, cam.fog.x, cam.fog.y), linear_fog(i.fogd.y, cam.fog.z, cam.fog.w));
    return vec4<f32>(mix(c.rgb, cam.fog_color.rgb, v * cam.fog_color.a), c.a);
}
