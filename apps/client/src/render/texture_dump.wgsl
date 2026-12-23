// Lays the layers of a sheet of textures out in a grid, one texel per pixel (texture_dump.rs).

struct Grid {
    columns: u32,
    // 1: a transparent texel is written opaque black.
    opaque_black: u32,
    unused: vec2<u32>,
}

@group(0) @binding(0) var<uniform> grid: Grid;
// One level of the sheet.
@group(0) @binding(1) var sheet: texture_2d_array<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<u32>(at.xy);
    let size = textureDimensions(sheet);
    let cell = pixel / size;
    let layer = cell.y * grid.columns + cell.x;
    if layer >= textureNumLayers(sheet) {
        return vec4(0.0);
    }
    let texel = textureLoad(sheet, pixel % size, layer, 0);
    if grid.opaque_black == 1u && texel.a == 0.0 {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    return texel;
}