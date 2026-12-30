//! Sky and light levels drawn with the shaders of packs: vertices written by hand, light levels of the card compared with
//! ours, images that live as long as the packs. The sky itself is compared with ours in `render/tests_ecarts_sh12.rs`.

use rc_testdata::need;

use super::pipelines::{DRAWN, Family, PackShaders};
use super::sky::{disc, end_box, square, stars, sunrise};
use super::tests::{installed, over, witness_pack};
use super::tests_ecarts_sh09::{accepted_pack, pack};
use super::tests_ecarts_sh13::cards;
use super::uniforms::FrameValues;
use super::vertices::Vertex;
use super::*;
use crate::options::Options;
use crate::render::upload::Uploader;
use crate::render::upload::tests::read;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The packs of `shaders` as a load leaves them, with their images.
pub(crate) fn loaded(
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    shaders: &PackShaderSources,
    pack: &std::path::Path,
    drawn: &[Family],
) -> Option<PackShaders> {
    let install = installed()?;
    let assets = over(&install, pack);
    let (mut packs, left_out) = PackShaders::new(device, shaders, FORMAT, drawn);
    let settings = atlas::settings(&Options::default(), device.limits().max_texture_dimension_2d);
    let lost = packs.as_mut().map(|packs| {
        let names: Vec<_> = packs.families.keys().flat_map(|family| atlas::read_by(*family)).copied().collect();
        let read = atlas::read(&assets, &names, settings).expect("atlases");
        let lost = packs.load_atlases((device, queue), &shaders.replaced, read, settings);
        packs.load_images((device, queue), &assets);
        lost
    });
    assert_eq!((left_out, lost.unwrap_or_default()), Default::default());
    packs
}

#[track_caller]
fn assert_near(found: &[Vertex], expected: &[([f32; 3], [f32; 2])]) {
    assert_eq!(found.len(), expected.len());
    for (i, (found, (position, uv))) in found.iter().zip(expected).enumerate() {
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.05);
        assert!(
            near(&found.position, position) && near(&found.uv, uv),
            "vertex {i}: {found:?}, not {position:?} {uv:?}"
        );
    }
}

#[test]
fn the_vertices_of_the_sky_are_the_game_s() {
    let still = |positions: &[[f32; 3]]| positions.iter().map(|p| (*p, [0.0; 2])).collect::<Vec<_>>();
    // A middle, then the eight sides from the west, and the first again; turned the other way under the eyes.
    let d = 362.04;
    let over = [
        [0.0, 16.0, 0.0],
        [-512.0, 16.0, 0.0],
        [-d, 16.0, -d],
        [0.0, 16.0, -512.0],
        [d, 16.0, -d],
        [512.0, 16.0, 0.0],
        [d, 16.0, d],
        [0.0, 16.0, 512.0],
        [-d, 16.0, d],
        [-512.0, 16.0, 0.0],
    ];
    assert_near(&disc(16.0), &still(&over));
    assert_near(&disc(-16.0), &still(&over.map(|[x, _, z]| [-x, -16.0, z])));

    let fan = sunrise();
    let quarter = |i: usize| fan[1 + i * 4];
    assert_near(
        &[fan[0], quarter(0), quarter(1), quarter(2), quarter(3), quarter(4)],
        &still(&[
            [0.0, 100.0, 0.0],
            [0.0, 120.0, -40.0],
            [120.0, 0.0, 0.0],
            [0.0, -120.0, 40.0],
            [-120.0, 0.0, 0.0],
            [0.0, 120.0, -40.0],
        ]),
    );
    assert_eq!((fan.len(), fan[0].color), (18, [255; 4]));
    assert!(fan[1..].iter().all(|v| v.color == [255, 255, 255, 0]));

    let corners = [[-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0]];
    let uv = [[0.1, 0.2], [0.3, 0.2], [0.3, 0.4], [0.1, 0.4]];
    assert_near(&square([0.1, 0.2, 0.3, 0.4]), &corners.into_iter().zip(uv).collect::<Vec<_>>());

    let ground = [
        ([-100.0, -100.0, -100.0], [0.0, 0.0]),
        ([-100.0, -100.0, 100.0], [0.0, 16.0]),
        ([100.0, -100.0, 100.0], [16.0, 16.0]),
        ([100.0, -100.0, -100.0], [16.0, 0.0]),
    ];
    let sky = end_box();
    assert_near(&sky[..4], &ground);
    assert!(sky.iter().all(|v| v.color == [40, 40, 40, 255]));
    // North, south, up, east, west: the coordinate that does not change.
    let sides = [(2, -100.0), (2, 100.0), (1, 100.0), (0, 100.0), (0, -100.0)];
    for (face, (axis, at)) in sky[4..].as_chunks::<4>().0.iter().zip(sides) {
        assert!(face.iter().all(|v| (v.position[axis] - at).abs() < 0.02), "{axis} {at}: {face:?}");
    }

    // Two triangles of ours have six vertices, the first and the last alike.
    let (stars, ours) = (stars(), crate::sky_mesh::stars());
    assert_eq!((stars.len(), ours.len()), (780 * 4, 780 * 6));
    for (star, ours) in stars.as_chunks::<4>().0.iter().zip(ours.as_chunks::<6>().0) {
        assert_eq!(star.each_ref().map(|v| v.position), [ours[0], ours[1], ours[2], ours[4]]);
        assert_eq!((ours[2], ours[5]), (ours[3], ours[0]));
    }
}

/// Noon, midnight, a cave with the brightness at its end, water by night vision, the boss of the End, darkness.
fn moments() -> Vec<rc_env::LightmapInput> {
    let noon = rc_env::LightmapInput {
        sky_factor: 1.0,
        sky_color: [1.0, 1.0, 1.0, 1.0],
        block_tint: [1.0, 0.85, 0.6, 1.0],
        ambient: [0.04, 0.04, 0.04, 1.0],
        night_vision_color: [0.6, 0.6, 0.65, 1.0],
        night_vision: 0.0,
        block_factor: 1.4,
        brightness: 0.5,
        boss_darken: 0.0,
        darkness: 0.0,
    };
    vec![
        noon,
        rc_env::LightmapInput { sky_factor: 0.24, sky_color: [0.5, 0.5, 1.0, 1.0], ..noon },
        rc_env::LightmapInput { sky_factor: 0.0, brightness: 1.0, ambient: [0.0; 4], ..noon },
        rc_env::LightmapInput { night_vision: 0.7, block_factor: 1.45, ..noon },
        rc_env::LightmapInput { boss_darken: 0.6, ambient: [0.2, 0.3, 0.25, 1.0], ..noon },
        rc_env::LightmapInput { darkness: 0.4, brightness: 0.0, ..noon },
    ]
}

/// What a frame puts where our drawing reads the light levels: the image, then the buffer.
struct Lit {
    texture: wgpu::Texture,
    colors: wgpu::Buffer,
}

impl Lit {
    fn new(device: &wgpu::Device) -> Lit {
        Lit {
            texture: device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }),
            colors: device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 1024,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
        }
    }

    /// One frame of `packs`.
    fn frame(&self, device: &wgpu::Device, queue: &wgpu::Queue, packs: &mut PackShaders) -> [Vec<u8>; 2] {
        let mut up = Uploader::new(device, true);
        packs.begin(&FrameValues { size: (16, 16), ..Default::default() }, None);
        packs.record_light();
        packs.draws.upload(queue, &mut up);
        let rows = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256 * 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        packs.encode_light(&mut encoder, &self.texture, Some(&self.colors));
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None };
        let to = wgpu::TexelCopyBufferInfo { buffer: &rows, layout };
        encoder.copy_texture_to_buffer(self.texture.as_image_copy(), to, self.texture.size());
        up.submit(queue, encoder.finish());
        let image = read(device, queue, &rows).chunks(256).flat_map(|row| row[..64].to_vec()).collect();
        [image, read(device, queue, &self.colors)]
    }
}

/// The program of the game gives the light levels that we compute, within one step of a colour, in the image and in the
/// buffer; between two ticks nothing is drawn, and what is there stays.
#[test]
fn the_light_levels_of_the_game_are_ours() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "light");
    let shaders = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Light]).expect("light");
        assert!(!packs.draw_on_the_frame() && !packs.draw_the_world(), "{backend:?}: the rest is left as it is");
        let lit = Lit::new(&device);
        let mut worst = 0;
        for (moment, input) in moments().into_iter().enumerate() {
            assert!(packs.takes_light(input));
            let ours = rc_env::lightmap(&input);
            for frame in ["tick", "between two ticks"] {
                for found in lit.frame(&device, &queue, &mut packs) {
                    assert_eq!(found.len(), ours.len());
                    for (i, (a, b)) in found.iter().zip(&ours).enumerate() {
                        let (sky, block) = (i / 64, i / 4 % 16);
                        assert!(
                            a.abs_diff(*b) <= 1,
                            "{backend:?}, {moment}, {frame}, sky {sky}, block {block}: {a} {b}"
                        );
                        worst = worst.max(a.abs_diff(*b));
                    }
                }
            }
        }
        eprintln!("{backend:?}: {worst} at most between the game's levels and ours");
    }
}

/// Half of the levels only: a program that draws nothing on the others leaves what was there, white at first.
#[test]
fn what_a_program_does_not_draw_stays_in_the_light() {
    let Some(install) = installed() else { return };
    let half = "#version 330\n#extension GL_ARB_separate_shader_objects : require\nlayout(location = 0) out vec4 o;\n\
                void main() { if (gl_FragCoord.x < 8.0) discard; o = vec4(0, 1, 0, 1); }\n";
    let folder = pack("half-light", &[("lightmap.fsh", half)]);
    let shaders = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, DRAWN).expect("light");
        assert_eq!(packs.families.keys().collect::<Vec<_>>(), [&Family::Light]);
        assert!(packs.images.names().is_empty() && packs.atlases.is_none());
        packs.takes_light(moments()[0]);
        for found in Lit::new(&device).frame(&device, &queue, &mut packs) {
            for (i, texel) in found.as_chunks::<4>().0.iter().enumerate() {
                let expected = if i % 16 < 8 { [255; 4] } else { [0, 255, 0, 255] };
                assert_eq!(*texel, expected, "{backend:?}, {i}");
            }
        }
    }
}

/// No image without a family of the packs that reads it, one that they share when there are two, and nothing after a load
/// without packs.
#[test]
fn the_images_of_the_packs_live_as_long_as_they_do() {
    let Some(install) = installed() else { return };
    let plain = "#version 330\n#extension GL_ARB_separate_shader_objects : require\nlayout(location = 0) out vec4 o;\n\
                 void main() { o = vec4(1); }\n";
    let (sky, light) = (pack("sky", &[("sky.fsh", plain)]), pack("only-light", &[("lightmap.fsh", plain)]));
    for (_, device, queue) in cards() {
        let names = |folder| {
            let shaders = accepted_pack(&install, folder);
            loaded((&device, &queue), &shaders, folder, DRAWN).map(|packs| {
                let atlases = packs.atlases.iter().flat_map(|atlases| atlases.names());
                (atlases.chain(packs.images.names()).collect(), packs.light.is_some())
            })
        };
        assert_eq!(names(&light), Some((vec![], true)));
        assert_eq!(names(&sky), Some((vec!["minecraft:celestials", "environment/end_sky"], false)));
        drop(names(&sky));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("done");
        let report = need(device.generate_allocator_report(), "memory report of the card");
        let left = report.map(|report| report.allocations.iter().filter(|a| a.name.contains("atlas")).count());
        assert_eq!(left.unwrap_or_default(), 0);
    }
}
