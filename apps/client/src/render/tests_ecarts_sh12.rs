//! The sky drawn with the shaders of a pack, the one of the game under our vertices and values, compared with our own: on
//! Vulkan and on DX12, by day, at dawn, at night, in the End, under water and over the horizon.

use super::*;
use crate::pack_shaders::PackShaderSources;
use crate::pack_shaders::draws::Layer;
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::tests::{installed, over, witness_pack};
use crate::pack_shaders::tests_ecarts_sh09::accepted_pack;
use crate::pack_shaders::tests_ecarts_sh12::loaded;
use crate::pack_shaders::tests_ecarts_sh13::cards;
use crate::pack_shaders::uniforms::{Block, FrameValues};
use crate::render::FrameEnv;

/// The sky of `view` alone, drawn with `packs`. `occluder`: angles of what hides its bottom.
fn with_packs(rig: &Rig, view: &View, packs: &mut PackShaders, occluder: Option<[f32; 2]>) -> Vec<u8> {
    let fog = rc_env::Fog {
        color: view.fog_color,
        env_start: 0.0,
        env_end: 1.0,
        render_start: 0.0,
        render_end: 1.0,
        sky_end: view.sky_fog_end,
        cloud_end: 0.0,
    };
    let env = FrameEnv {
        fog,
        sky: view.sky_color,
        dome: view.parts.dome,
        occluder,
        bodies: view.frame,
        far: view.far,
        render_distance: 32,
        fluid: false,
    };
    let mut up = Uploader::new(&rig.device, true);
    packs.begin(&FrameValues { size: rig.size, ..Default::default() }, None);
    packs.draws.set(Block::Projection(perspective(70.0, rig.size.0 as f32 / rig.size.1 as f32, 0.05, view.far)));
    packs.record_sky(crate::camera::view_rotation(view.yaw, view.pitch), &env);
    packs.draws.upload(&rig.queue, &mut up);

    let mut encoder = rig.device.create_command_encoder(&Default::default());
    {
        let c = view.fog_color.map(f64::from);
        let clear = wgpu::Color { r: c[0], g: c[1], b: c[2], a: 0.0 };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &rig.color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &rig.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        packs.draws.replay(Family::Sky, Layer::Solid, &mut pass);
    }
    let row = Some(rig.size.0 * 4);
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: row, rows_per_image: None };
    let to = wgpu::TexelCopyBufferInfo { buffer: &rig.readback, layout };
    encoder.copy_texture_to_buffer(rig.color.as_image_copy(), to, rig.color.size());
    up.submit(&rig.queue, encoder.finish());
    read(&rig.device, &rig.queue, &rig.readback)
}

/// Images of the installed game.
fn assets_of_the_game(assets: &rc_assets::Assets) -> SkyAssets {
    let load = |name: &str| rc_assets::texture::load(assets, &format!("minecraft:environment/{name}"));
    let bodies = [
        "sun",
        "moon/full_moon",
        "moon/waning_gibbous",
        "moon/third_quarter",
        "moon/waning_crescent",
        "moon/new_moon",
        "moon/waxing_crescent",
        "moon/first_quarter",
        "moon/waxing_gibbous",
        "end_flash",
    ];
    let celestial = bodies.iter().map(|name| load(&format!("celestial/{name}")).expect("image of the game")).collect();
    SkyAssets { celestial, clouds: None, end_sky: load("end_sky") }
}

/// Pixels whose colours differ by more than `step`.
fn unlike(a: &[u8], b: &[u8], step: u8) -> usize {
    let unlike = |(a, b): (&[u8; 4], &[u8; 4])| a[..3].iter().zip(&b[..3]).any(|(a, b)| a.abs_diff(*b) > step);
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|pair| unlike(*pair)).count()
}

#[test]
fn the_sky_of_a_pack_that_changes_nothing_is_ours() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "sky");
    let shaders: std::sync::Arc<PackShaderSources> = accepted_pack(&install, &folder);
    let assets = assets_of_the_game(&over(&install, &folder));
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Sky]).expect("sky");
        let rig = Rig::new(device, queue, (256, 144));
        let mut ours = rig.sky_draw(SkyOrder::BeforeTerrain);
        ours.sky = Sky::with_order(&rig.device, &rig.queue, FORMAT, &assets, SkyOrder::BeforeTerrain);
        let mut views = views();
        views.retain(|(view, _)| !["leaves against the sky", "cave"].contains(&view.name));
        // The moon in each of its phases, right in front of the eyes.
        let night = views.iter().find(|(v, _)| v.name == "night").expect("night").0.clone();
        for moon_phase in 0..8 {
            let frame = SkyFrame { moon_phase, moon_deg: 40.0, sun_deg: 220.0, ..night.frame };
            let view = View { name: "moon", pitch: -50.0, frame, ..night.clone() };
            views.push((view.clone(), View { frame: SkyFrame { rain: 1.0, ..frame }, ..view }));
        }
        for (view, without) in views {
            let [view, without] = [view, without].map(|view| View { quads: Vec::new(), ..view });
            let found = with_packs(&rig, &view, &mut packs, view.parts.occluder.then_some(view.hidden));
            let expected = rig.render(&view, &mut ours);
            let shown = unlike(&expected, &rig.render(&without, &mut ours), 0);
            let (far, near) = (unlike(&found, &expected, 8), unlike(&found, &expected, 1));
            let phase = view.frame.moon_phase;
            eprintln!("{backend:?}, {} {phase}: {shown} pixels show it, {near} not alike, {far} far apart", view.name);
            assert!(shown > 20, "{backend:?}, {}: nothing to see", view.name);
            // The discs are not cut in the same triangles: the edge of a body may fall on the next pixel.
            assert!(
                far <= 5 && near <= 20,
                "{backend:?}, {} {phase}: {far} pixels far apart, {near} unlike",
                view.name
            );
        }
    }
}

/// The colour of the fog covers the sky from the second angle over the horizon down, nothing changes from the first one
/// up, and one goes into the other smoothly in between: in our sky and with the programs of the game.
#[test]
fn the_bottom_of_the_sky_is_hidden_between_two_angles() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "sky-occluder");
    let shaders: std::sync::Arc<PackShaderSources> = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Sky]).expect("sky");
        let rig = Rig::new(device, queue, (256, 144));
        let view = View { pitch: 0.0, quads: Vec::new(), ..day() };
        let mut ours = rig.sky_draw(SkyOrder::AfterOpaque);
        let uncovered = View { parts: SkyParts { occluder: false, ..view.parts }, ..view.clone() };
        let bares = [with_packs(&rig, &view, &mut packs, None), rig.render(&uncovered, &mut ours)];
        let angles = [[-1.0, -8.0], [40.0, 20.0], [15.0, 10.0]];
        for ([start, end], of_ours) in angles.into_iter().flat_map(|angles| [(angles, false), (angles, true)]) {
            let bare = &bares[usize::from(of_ours)];
            let found = if of_ours {
                rig.render(&View { hidden: [start, end], ..view.clone() }, &mut ours)
            } else {
                with_packs(&rig, &view, &mut packs, Some([start, end]))
            };
            let mut seen = [0; 3];
            for (i, (found, bare)) in found.as_chunks::<4>().0.iter().zip(bare.as_chunks::<4>().0).enumerate() {
                // From the middle of the image, for a field of view of 70 degrees over 144 rows.
                let [x, y] = [i % 256, i / 256].map(|at| at as f32 + 0.5);
                let [right, up] = [x - 128.0, 72.0 - y].map(|at| at / 72.0 * 35.0_f32.to_radians().tan());
                let angle = (up / (1.0 + right * right + up * up).sqrt()).asin().to_degrees();
                let part = ((angle - start) / (end - start)).clamp(0.0, 1.0);
                let part = part * part * (3.0 - 2.0 * part);
                seen[if part == 0.0 {
                    0
                } else if part == 1.0 {
                    2
                } else {
                    1
                }] += 1;
                for channel in 0..3 {
                    let expected = f32::from(bare[channel]) * (1.0 - part) + view.fog_color[channel] * 255.0 * part;
                    let far = (f32::from(found[channel]) - expected).abs();
                    assert!(far <= 1.6, "{backend:?}, {start} to {end}: {found:?} at {angle}, not {expected}");
                }
            }
            assert!(seen[1] > 200 && seen[2] > 200, "{backend:?}, {start} to {end}: {seen:?}");
        }
    }
}
