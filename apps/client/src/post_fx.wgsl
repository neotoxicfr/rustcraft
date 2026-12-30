// Full-screen image effects (docs/specs/miscellaneous.md § 6.3): passes with one triangle
// covering the screen. Coordinates `t` in the game's convention (v = 0 at the bottom).
//
// The work images are laid out like the game's, first row at the bottom, and drawn that way: some passes read right
// between two rows, and the one the card then takes depends on how `t` was rounded, thus on the direction of the
// drawing. Only the frame starts from its top: `flip` to read its copy, `vs` to draw into it.

struct Cfg {
    size: vec2<f32>,
    dir: vec2<f32>,
    radius: f32,
    rotation: f32,
    pad: vec2<f32>,
    scale: vec2<f32>,
    offset: vec2<f32>,
    scissor: vec4<f32>,
    vignette: vec4<f32>,
    modulate: vec4<f32>,
};

@group(0) @binding(0) var<uniform> cfg: Cfg;
@group(0) @binding(1) var in_tex: texture_2d<f32>;
@group(0) @binding(2) var blur_tex: texture_2d<f32>;
@group(0) @binding(3) var linear_s: sampler;
@group(0) @binding(4) var nearest_s: sampler;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) t: vec2<f32>,
};

fn corner(vi: u32, up: f32) -> Out {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var o: Out;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, (uv.y * 2.0 - 1.0) * up, 0.0, 1.0);
    o.t = uv;
    return o;
}

// Into the frame.
@vertex
fn vs(@builtin(vertex_index) vi: u32) -> Out {
    return corner(vi, 1.0);
}

// Into a work image.
@vertex
fn vs_work(@builtin(vertex_index) vi: u32) -> Out {
    return corner(vi, -1.0);
}

fn flip(t: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(t.x, 1.0 - t.y);
}

// The frame, laid out like a work image.
@fragment
fn fs_turn(i: Out) -> @location(0) vec4<f32> {
    return textureSampleLevel(in_tex, nearest_s, flip(i.t), 0.0);
}

fn sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let l = dot(c, vec3<f32>(0.3, 0.59, 0.11));
    return l + (c - l) * s;
}

// The game's box blur: bilinear reads between two pixels, last pixel at half weight.
@fragment
fn fs_blur(i: Out) -> @location(0) vec4<f32> {
    let step = cfg.dir / cfg.size;
    let r = cfg.radius;
    var acc = vec4<f32>(0.0);
    var a = -r + 0.5;
    loop {
        if a > r { break; }
        acc += textureSampleLevel(in_tex, linear_s, i.t + step * a, 0.0);
        a += 2.0;
    }
    acc += textureSampleLevel(in_tex, linear_s, i.t + step * r, 0.0) / 2.0;
    return acc / (r + 0.5);
}

// 80% negative (enderman).
@fragment
fn fs_invert(i: Out) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(in_tex, nearest_s, flip(i.t), 0.0).rgb;
    return vec4<f32>(mix(c, 1.0 - c, 0.8), 1.0);
}

// Green vision of the creeper: green channel = luminance, saturation 1.8.
fn green_vision(c: vec3<f32>) -> vec3<f32> {
    let g = dot(c, vec3<f32>(0.3, 0.59, 0.11));
    return sat(vec3<f32>(0.0, g, 0.0), 1.8);
}

// Where the 4 × 4 mosaic block of the pixel at `t` reads its colour: the block's corner.
fn mosaic_corner(t: vec2<f32>) -> vec2<f32> {
    let mosaic = cfg.size / 4.0;
    // On the edge of the corner pixel: how this is rounded says which of two pixels is read, as in the game.
    return floor(t * mosaic) / mosaic;
}

// 16 levels per channel, saturation 1.5.
fn sixteen_levels(c: vec3<f32>) -> vec3<f32> {
    return sat(floor(c * 16.0) / 16.0, 1.5);
}

// What an 8-bit target holds once `c` is written into it and read back: clamped to [0, 1],
// rounded to the nearest of the 256 levels.
fn as_stored_in_8_bits(c: vec3<f32>) -> vec3<f32> {
    return floor(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0 + 0.5) / 255.0;
}

// Creeper 1: green vision.
@fragment
fn fs_color(i: Out) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(in_tex, nearest_s, flip(i.t), 0.0).rgb;
    return vec4<f32>(green_vision(c), 1.0);
}

// Creeper 2: 4 × 4 mosaic, 16 levels, saturation 1.5.
@fragment
fn fs_bits(i: Out) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(in_tex, nearest_s, mosaic_corner(i.t), 0.0).rgb;
    return vec4<f32>(sixteen_levels(c), 1.0);
}

// Creeper in one pass: the green vision of the block's corner pixel, rounded as an 8-bit target
// between the two passes should store it, then the 16 levels. A GPU's own write may round a value
// near a half the other way: then the colour comes out one level away from the two passes. Always the corner pixel,
// where the game may take the one below.
@fragment
fn fs_creeper(i: Out) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(in_tex, nearest_s, flip(mosaic_corner(i.t) + 0.5 / cfg.size), 0.0).rgb;
    return vec4<f32>(sixteen_levels(as_stored_in_8_bits(green_vision(c))), 1.0);
}

struct Eye {
    @builtin(position) pos: vec4<f32>,
    @location(0) t: vec2<f32>,
    // Rotated and scaled, once per vertex like the game: per pixel, it would not be rounded the same.
    @location(1) s: vec2<f32>,
};

@vertex
fn vs_spider(@builtin(vertex_index) vi: u32) -> Eye {
    let o = corner(vi, -1.0);
    let a = radians(cfg.rotation);
    let ca = cos(a);
    let sa = sin(a);
    let s = vec2<f32>(o.t.x * ca - o.t.y * sa, o.t.y * ca + o.t.x * sa) * cfg.scale + cfg.offset;
    return Eye(o.pos, o.t, s);
}

// Spider: vignette rotated and scaled over a background.
@fragment
fn fs_spider(i: Eye) -> @location(0) vec4<f32> {
    let s = i.s;
    let scaled = textureSampleLevel(in_tex, nearest_s, s, 0.0);
    let back = textureSampleLevel(blur_tex, nearest_s, i.t, 0.0);
    var o = scaled;
    let sc = cfg.scissor;
    let vg = cfg.vignette;
    if s.x < sc.x || s.y < sc.y || s.x > sc.z || s.y > sc.w {
        o = back;
    }
    if s.x < vg.x { o = mix(back, o, (sc.x - s.x) / (sc.x - vg.x)); }
    if s.y < vg.y { o = mix(back, o, (sc.y - s.y) / (sc.y - vg.y)); }
    if s.x > vg.z { o = mix(back, o, (sc.z - s.x) / (sc.z - vg.z)); }
    if s.y > vg.w { o = mix(back, o, (sc.w - s.y) / (sc.w - vg.w)); }
    return vec4<f32>(o.rgb, 1.0);
}

// Modulated copy.
@fragment
fn fs_blit(i: Out) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(in_tex, nearest_s, i.t, 0.0);
    return vec4<f32>(c.rgb * cfg.modulate.rgb, 1.0);
}
