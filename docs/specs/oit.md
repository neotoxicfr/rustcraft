# Improved transparency ("improvedTransparency" option)

Video option of the game (off by default, turned on by the "Fabulous" preset, toggled by
F3 + X). With the option off, classic rendering is unchanged. With the option on, translucent surfaces are
no longer blended in drawing order: an **order-independent** transparency composites
them. Code: `apps/client/src/oit.rs`, `oit.wgsl`, `oit_passes.wgsl`, and one
`<family>_oit.wgsl` file per translucent family.

## 1. Targets (frame size, created on activation)

| Target | Format | Clear | Role |
|---|---|---|---|
| bounds | RG32F, MAX blend | (0, −FLT_MAX) | (depth, −depth) |
| opaque bounds | R32F, MAX blend | 0 | depth if opaque |
| pruned bounds | RG32F | copy of the bounds | bounds after pruning |
| bins 0-3, 4-7 | RGBA16F, additive | 0 | absorbance by slice of depth |
| accumulation | RGBA16F, additive | 0 | attenuated premultiplied color |
| cloud image and its depth | color of the frame, D32F | transparent, 0 | nearest cloud face at each pixel |
| terrain depth | D32F | copy + boat water mask | translucent terrain test |

With `RUSTCRAFT_OPT_OIT_COMPACT_BOUNDS=0`, bounds and pruned bounds are one RGBA32F target each,
cleared to (−FLT_MAX, 0, 0, 0) and holding (−distance, distance, depth, depth if opaque). The
compact layout computes the distances from the depths when they are read: the distance decreases
as the reversed depth grows, so the distance of the largest depth is the smallest distance (up to
the rounding of the GPU's division, which differs between shaders: docs/perf.md, C3-M13).

MAX blending on a 32-bit float target requires the GPU feature "float32 blendable" (Vulkan and
DX12 offer it); without it the option has no effect.

## 2. Steps of each translucent surface

Distance from a device depth `d` (reversed depth [0, 1]): `P[3][2] / (d + P[2][2])`
with the frame's projection (shake and bob included).

1. **Bounds**: fragment discarded below 0.01 alpha; output (d, −d) and d if alpha > 0.99
   otherwise 0 (RGBA32F layout: (−dist, dist, d, d if alpha > 0.99 otherwise 0)).
2. **Transmittance**: depth brought into [0, 1] between the near bound and the far bound
   of the pixel; if 3/4 of the range exceed 10 blocks, the first 6 of the 8 bins cover the
   first 10 blocks, the last 2 the rest. Absorbance `clamp(−ln(max(1 − α, 1e-4)), 0, 4)`
   added into the two targets, as what is in front of 8 depths: the bins behind the fragment take all
   of it, its own bin what is left of that bin behind it, those in front nothing.
   Additive surfaces (lightning, dragon beams, energy swirls, border): nothing.
3. **Accumulation**: transmittance in front of the fragment (own contribution removed, interpolated
   between its bin and the previous one) × (rgb·α, α); additive surfaces: own transmittance 1,
   accumulated alpha 0. The fog comes **first** (since 26.4), on the color of the fragment before its alpha
   and the transmittance are applied.

All the steps test depth ("≥") without writing or shifting it. Face culling: that
of the game's pipeline for each type (terrain, items and moving blocks, particles, eyes, lightning,
beams, shadows, detailed clouds, halos, cracks, displays: back faces; translucent
models, swirls, weather, border, outlines, debug, flat clouds: both faces).

## 3. Frame order

1. Solids pass: sky, opaque and cutout terrain, opaque and cutout entities (including the
   special item models, the blended patterns of theirs and of the placed banners, the glints in a separate
   pass, then the cracks of these models), faces without
   translucency of items, leashes, opaque texts without background (name tags, signs, displays),
   beam cores and portals, contrasted outline, opaque particles, opaque lines.
2. Water mask: main depth copied into the terrain depth, then boats.
3. For each step (bounds, transmittance, accumulation): translucent terrain (terrain
   depth); elements (shadows, translucent models, eyes, lightning, swirls, beams, translucent name tags and
   displays, normal outline, halos, cracks of translucent blocks only (textures `destroy_oit_stage_<n>`; those of opaque
   blocks stay in the solids pass, classic blending), translucent particles, translucent
   lines, border, weather, clouds) in the main depth; after the bounds: pruning
   (copy of the bounds, then nearly opaque fragments written into the main depth, far
   bound brought in front of them), then the water mask redone. The clouds (since 26.4) are drawn before the
   solids pass into an image of their own, with their fog and their own depth; one full-screen triangle takes them
   through the steps, at the depth read from that image.
4. Composition (premultiplied alpha): coverage = 1 − total transmittance (1 below 0.02), accumulated
   color × coverage / accumulated alpha (1 if the alpha is zero: additive light); pixel with no
   coverage or light left as is; depth of the nearest translucent surface
   written.
5. Texts seen through, then "always in front" lines; hand, outline of glowing entities, then
   interface, as in classic.

With the shaders of a pack (`resource-packs.md` § 6.3), what the pack draws goes through the same steps by its own pipelines, and
the pruning and the composition are drawn with its programs too. The bounds then keep the four numbers of the game.

The background of a name is a hundredth of a pixel behind its letters, as in the game: at the same depth, the two would be
blended evenly and the letters come out too pale.

## 4. Known differences

- Block meshes carried by entities (falling blocks, minecart contents): filed
  entirely as translucent (the game separates the layers of the block); an opaque block there stays opaque
  (transmittance below 0.02).
- Debug lines: opaque faces and texts go through the steps (the game keeps them opaque).
