// An image of the same size as the target, first row last.

@group(0) @binding(0) var image: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn turned(at: vec4<f32>) -> vec4<f32> {
    let texel = vec2<i32>(at.xy);
    return textureLoad(image, vec2<i32>(texel.x, i32(textureDimensions(image).y) - 1 - texel.y), 0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return turned(at);
}

// A depth laid over another one: where nothing was drawn, the other one stays.
@fragment
fn fs_over(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let depth = turned(at);
    if depth.r == 0.0 {
        discard;
    }
    return depth;
}
