// Debug lines (docs/specs/debug-f3.md § 8).
// Segments: one per instance, widened into a quadrilateral of constant thickness in pixels, own
// color, world fog. Zero-length segment = point: square
// of `width` pixels, no fog. Faces: one solid quadrilateral per instance, no fog.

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

struct Style {
    // Screen size (px).
    screen: vec4<f32>,
};

@group(0) @binding(0) var<uniform> cam: Camera;
@group(1) @binding(0) var<uniform> style: Style;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) fogd: vec2<f32>,
};

// Layer offset (1 − 1/4096) then line shrink (1 − 1/256), towards the camera:
// a line lying on a face is not hidden by it.
const LINE_SHRINK: f32 = (1.0 - 1.0 / 256.0) * (1.0 - 1.0 / 4096.0);
const FACE_SHRINK: f32 = 1.0 - 1.0 / 4096.0;

fn fog_dist(p: vec3<f32>) -> vec2<f32> {
    let d = p - cam.eye.xyz;
    return vec2<f32>(length(d), max(length(d.xz), abs(d.y)));
}

// Corner of vertex `v` (0 to 5) of a segment's quadrilateral (two triangles 0-1-2 and 2-1-3) and
// of a filled face (0-1-2 and 0-2-3).
//#if PACKED_SHADER_CONSTANTS
// One nibble per vertex, from vertex 0 (low bits) to vertex 5: an array literal indexed by the
// vertex index may be copied into local memory for every vertex, a shift is not.
fn segment_corner(v: u32) -> u32 {
    return (0x312210u >> (v * 4u)) & 0xfu;
}
fn face_corner(v: u32) -> u32 {
    return (0x320210u >> (v * 4u)) & 0xfu;
}
//#else
fn segment_corner(v: u32) -> u32 {
    return array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[v];
}
fn face_corner(v: u32) -> u32 {
    return array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u)[v];
}
//#endif

@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) width: f32,
) -> Out {
    return segment_vertex(segment_corner(vi), a, b, color, width);
}

// Corner `k` (0..3) of the quadrilateral of segment `a`-`b` (shared with tech_cells.wgsl).
fn segment_vertex(k: u32, a: vec3<f32>, b: vec3<f32>, color: vec4<f32>, width: f32) -> Out {
    var o: Out;
    o.color = color;
    let size = style.screen.xy;
    if all(a == b) {
        // Point: square of `width` pixels, without layer offset nor fog.
        let c = cam.view_proj * vec4<f32>(a, 1.0);
        let sx = select(-1.0, 1.0, k % 2u == 1u);
        let sy = select(-1.0, 1.0, k >= 2u);
        let off = vec2<f32>(sx, sy) * width / size;
        o.pos = vec4<f32>(c.xy + off * c.w, c.z, c.w);
        o.fogd = vec2<f32>(-1e9);
        return o;
    }
    // What the game gives to the program of the lines: the whole way of the segment, no axis of it past one block, in
    // 127ths. A long slanted line is not widened square to its way. Under a negative width, a true direction.
    let along = select(b - a, normalize(b - a), width < 0.0);
    let way = trunc(clamp(along, vec3<f32>(-1.0), vec3<f32>(1.0)) * 127.0) / 127.0;
    let p = select(a, b, k >= 2u);
    let c0 = line_position(p);
    let c1 = line_position(p + way);
    let n0 = c0.xyz / c0.w;
    let d = (c1.xy / c1.w - n0.xy) * size;
    o.fogd = fog_dist(p);
    if dot(d, d) == 0.0 {
        o.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return o;
    }
    let sd = normalize(d);
    var off = vec2<f32>(-sd.y, sd.x) * abs(width) / size;
    if off.x < 0.0 {
        off = -off;
    }
    if k % 2u == 1u {
        off = -off;
    }
    o.pos = vec4<f32>((n0 + vec3<f32>(off, 0.0)) * c0.w, c0.w);
    return o;
}

fn line_position(p: vec3<f32>) -> vec4<f32> {
    let e = cam.eye.xyz;
    return cam.view_proj * vec4<f32>(e + (p - e) * LINE_SHRINK, 1.0);
}

fn linear_fog(d: f32, s: f32, e: f32) -> f32 {
    if d <= s { return 0.0; }
    if d >= e { return 1.0; }
    return (d - s) / (e - s);
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    let v = max(linear_fog(i.fogd.x, cam.fog.x, cam.fog.y), linear_fog(i.fogd.y, cam.fog.z, cam.fog.w));
    return vec4<f32>(mix(i.color.rgb, cam.fog_color.rgb, v * cam.fog_color.a), i.color.a);
}

struct FaceOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_face(
    @builtin(vertex_index) vi: u32,
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) p2: vec3<f32>,
    @location(3) p3: vec3<f32>,
    @location(4) color: vec4<f32>,
) -> FaceOut {
    let k = face_corner(vi);
    var p = p0;
    if k == 1u {
        p = p1;
    } else if k == 2u {
        p = p2;
    } else if k == 3u {
        p = p3;
    }
    let e = cam.eye.xyz;
    var o: FaceOut;
    o.pos = cam.view_proj * vec4<f32>(e + (p - e) * FACE_SHRINK, 1.0);
    o.color = color;
    return o;
}

@fragment
fn fs_face(i: FaceOut) -> @location(0) vec4<f32> {
    if i.color.a == 0.0 {
        discard;
    }
    return i.color;
}
