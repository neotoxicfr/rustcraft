// Beam halos, improved transparency (continuation of block_fx.wgsl and oit.wgsl).

@fragment
fn fs_halo_bounds(i: BeamOut) -> OitBounds {
    return oit_depth_bounds(i.pos, beam_color(i).a);
}

@fragment
fn fs_halo_trans(i: BeamOut) -> OitCoeffs {
    return oit_add_transmittance(i.pos, 1.0 - beam_color(i).a);
}

@fragment
fn fs_halo_accum(i: BeamOut) -> @location(0) vec4<f32> {
    let c = beam_color(i);
    let v = max(linear_fog(i.fogd.x, cam.fog.x, cam.fog.y), linear_fog(i.fogd.y, cam.fog.z, cam.fog.w));
    return oit_accumulate(i.pos, vec4<f32>(mix(c.rgb, cam.fog_color.rgb, v * cam.fog_color.a), c.a), false);
}
