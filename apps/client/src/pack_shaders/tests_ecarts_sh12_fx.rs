//! Clouds, border of the world, lines, debug displays, leashes, beams, portals and cracks drawn with the shaders of a
//! pack, those of the game under our vertices and values, compared with our own on Vulkan and on DX12; what the card
//! reads of them, written by hand. The lightning is in `entity_render/tests_ecarts_sh12.rs`.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use rc_assets::texture::Image;
use rc_data::{Aabb, VersionData};

use super::draws::Layer as Place;
use super::fx::{View, line};
use super::pipelines::{DRAWN, Family, PackShaders};
use super::tests::{installed, over, witness_pack};
use super::tests_ecarts_sh09::{accepted_pack, pack};
use super::tests_ecarts_sh12::loaded;
use super::tests_ecarts_sh13::cards;
use super::uniforms::{Block, FrameValues};
use crate::block_fx::{BeamVertex, BlockFx, FxFrame, PortalVertex};
use crate::crack::{Cracked, CrackedBlock, Cracking, Cracks, ModelFace};
use crate::debug_render::{DebugLines, Layer, box_edges};
use crate::glyph_pool::tests::{SIZE, Target, test_projection};
use crate::leash::{LeashRenderer, ROPE_VERTICES, Rope, geometry, strip};
use crate::outline::Outline;
use crate::render::upload::Uploader;
use crate::sky::{CloudFrame, Sky, SkyAssets, SkyFrame};
use crate::sky_mesh::{CloudKey, CloudMap, CloudSide, cloud_bytes};
use crate::tech_blocks::CellInstance;
use crate::weather_render::{WallFrame, WallVert, WeatherImages, WeatherRenderer};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const NO_FOG: rc_env::Fog = rc_env::Fog {
    color: [0.0; 4],
    env_start: 1e9,
    env_end: 2e9,
    render_start: 1e9,
    render_end: 2e9,
    sky_end: 1e9,
    cloud_end: 1e9,
};

fn image(assets: &rc_assets::Assets, name: &str) -> Image {
    rc_assets::texture::load(assets, &format!("minecraft:{name}")).expect("image of the game")
}

/// Pixels whose colours differ by more than `step`.
fn unlike(a: &[u8], b: &[u8], step: u8) -> usize {
    let unlike = |(a, b): (&[u8; 4], &[u8; 4])| a[..3].iter().zip(&b[..3]).any(|(a, b)| a.abs_diff(*b) > step);
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|pair| unlike(*pair)).count()
}

/// The six vertices of a rectangle at depth `z`.
fn rectangle([x, y, w, h]: [f32; 4], z: f32) -> [[f32; 3]; 6] {
    let corner = [[x, y, z], [x + w, y, z], [x + w, y + h, z], [x, y + h, z]];
    [0, 1, 2, 0, 2, 3].map(|i| corner[i])
}

/// Everything small that a frame shows, seen from the origin towards the north.
struct Scene {
    outline: Outline,
    cracks: Cracks,
    leash: LeashRenderer,
    block_fx: BlockFx,
    fx: FxFrame,
    debug: DebugLines,
    weather: WeatherRenderer,
}

impl Scene {
    fn new((device, queue): (&wgpu::Device, &wgpu::Queue), target: &Target, assets: &rc_assets::Assets) -> Scene {
        let camera = &target.cam_layout;
        let mut cracks = Cracks::new(device, camera, FORMAT);
        let stages: Vec<Image> = (0..10).map(|stage| image(assets, &format!("block/destroy_stage_{stage}"))).collect();
        cracks.load(queue, &stages);
        let mut block_fx = BlockFx::new(device, camera, FORMAT);
        block_fx.set_textures(device, queue, crate::block_fx::images(assets).each_ref());
        let mut weather = WeatherRenderer::new(device, camera, FORMAT);
        let forcefield = Some(image(assets, "misc/forcefield"));
        weather.set_images(WeatherImages { rain: None, snow: None, forcefield });
        Scene {
            outline: Outline::new(device, camera, FORMAT),
            cracks,
            leash: LeashRenderer::new(device, camera, FORMAT),
            block_fx,
            fx: FxFrame::default(),
            debug: DebugLines::new(device, camera, FORMAT),
            weather,
        }
    }

    fn clear(&mut self) {
        self.outline.set(None);
        self.outline.high_contrast = false;
        self.crack(&[]);
        self.leash.verts.clear();
        self.fx.clear();
        self.debug.clear();
        self.debug.clip = Some(([0.0; 3], [0.0, 0.0, -1.0]));
        self.weather.wall.order.clear();
    }

    fn target(&mut self, translucent: bool) {
        let block = [Aabb { min: [0.0; 3], max: [1.0; 3] }];
        self.outline.set(Some((0, &block, [-1.7, -1.2, -4.5], translucent)));
    }

    fn crack(&mut self, blocks: &[CrackedBlock]) {
        let models = crate::crack::tests::test_models();
        self.cracks.set_blocks(&models, &VersionData::default(), Cracked::blocks_only(blocks), [0; 2]);
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, up: &mut Uploader) {
        let size = (SIZE, SIZE);
        self.outline.upload(queue, up, size);
        self.cracks.upload(queue, up);
        self.leash.upload(queue, up);
        self.block_fx.upload(queue, up, &self.fx);
        self.debug.upload_geometry(device, queue, up, size);
        self.weather.upload(device, queue, up);
    }

    /// In the order of the frame.
    fn ours(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.cracks.draw(pass, Cracking::Blocks);
        self.leash.draw(pass);
        self.block_fx.draw_portals(pass);
        self.block_fx.draw_beams(pass, false);
        self.outline.draw(pass, false);
        self.debug.draw(pass, Layer::Depth);
        self.cracks.draw(pass, Cracking::Blended);
        self.outline.draw(pass, true);
        self.weather.wall.draw(pass);
        self.debug.draw(pass, Layer::Front);
        self.debug.draw(pass, Layer::Crosshair);
    }

    fn record(&self, packs: &mut PackShaders, target: &Target) {
        let view = View { rotation: Mat4::IDENTITY, eye: Vec3::ZERO, fog: &NO_FOG };
        packs.draws.set(Block::Projection(test_projection()));
        packs.record_border(&view, &self.weather.wall);
        packs.record_cracks(&view, &self.cracks);
        packs.record_leashes(&view, &self.leash.verts, &target.lightmap);
        packs.record_lines(&view, &self.outline, &self.debug, SIZE);
        packs.record_debug(&view, &self.debug);
        packs.record_portals(&view, &self.fx);
        packs.record_beams(&view, &self.fx);
        packs.record_crosshair(test_projection(), &self.debug);
    }

    fn by_packs(&self, packs: &PackShaders, pass: &mut wgpu::RenderPass<'_>) {
        let replay = |family, layer, pass: &mut wgpu::RenderPass<'_>| {
            packs.draws.replay(family, layer, pass);
            if layer == Place::Solid {
                packs.draws.replay(family, Place::Blended, pass);
            }
        };
        for (family, layer) in [
            (Family::Cracks, Place::Solid),
            (Family::Leash, Place::Solid),
            (Family::Portals, Place::Solid),
            (Family::Beams, Place::Solid),
            (Family::Lines, Place::Solid),
        ] {
            replay(family, layer, pass);
        }
        self.debug.draw_in_the_world(pass, &|family, layer, pass| {
            replay(family, layer, pass);
            true
        });
        for (family, layer) in [
            (Family::Cracks, Place::Translucent),
            (Family::Lines, Place::Translucent),
            (Family::WorldBorder, Place::Translucent),
        ] {
            packs.draws.replay(family, layer, pass);
        }
        let side = SIZE as f32;
        pass.set_viewport(0.0, 0.0, side, side, 1.0, 1.0);
        packs.draws.replay(Family::Lines, Place::Front, pass);
        pass.set_viewport(0.0, 0.0, side, side, 0.0, 1.0);
        packs.draws.replay(Family::Lines, Place::Crosshair, pass);
    }
}

type Case = (&'static str, fn(&mut Scene));

/// What each frame of the comparison shows.
const CASES: &[Case] = &[
    ("outline", |s| s.target(false)),
    ("outline of a translucent block", |s| s.target(true)),
    ("outline in high contrast", |s| {
        s.outline.high_contrast = true;
        s.target(true);
    }),
    ("cracks", |s| {
        s.crack(&[
            CrackedBlock { pos: [-3, 0, -6], state: 0, stage: 9 },
            CrackedBlock { pos: [-1, -2, -5], state: 1, stage: 5 },
            CrackedBlock { pos: [1, -1, -5], state: 2, stage: 7 },
            CrackedBlock { pos: [0, 1, -7], state: 0, stage: 9 },
        ]);
    }),
    ("leashes", |s| {
        for (start, end) in [([-1.5, 1.2, -3.0], [1.0, 0.3, -4.0]), ([-1.0, -0.2, -3.0], [1.2, -1.0, -3.5])] {
            geometry(&Rope { start, end, sag: true }, [(15, 15), (3, 12)], [0, 0], &mut s.leash.verts);
        }
    }),
    ("beams", |s| {
        let beam =
            |color: u32, tex: u32| move |pos: [f32; 3]| BeamVertex { pos, uv: [pos[0], pos[1] * 0.7], color, tex };
        s.fx.beams.extend(rectangle([-1.5, -1.5, 0.6, 3.0], -5.0).map(beam(0xff40_c0ff, 0)));
        s.fx.beams.extend(rectangle([1.0, -1.5, 0.6, 3.0], -5.0).map(beam(0xffff_80ff, 1)));
        // The farthest first, as they are drawn.
        s.fx.halos.extend(rectangle([-1.7, -1.5, 1.0, 3.0], -4.9).map(beam(0x50ff_ffff, 0)));
        s.fx.halos.extend(rectangle([-1.2, -1.0, 1.0, 1.5], -4.5).map(beam(0x8000_ff00, 0)));
    }),
    ("portals", |s| {
        s.fx.time = 0.0415;
        for (place, layers) in [([-1.6, -1.0, 1.4, 1.8], 15), ([0.3, -1.0, 1.4, 1.8], 16)] {
            s.fx.portals.extend(rectangle(place, -4.0).map(|pos| PortalVertex { pos, layers }));
        }
    }),
    ("traces", |s| {
        s.debug.cuboid(Layer::Depth, [-1.5, -1.4, -4.5], [-0.3, -0.2, -3.6], 0xffff_3030, 2.0);
        s.debug.cuboid(Layer::Depth, [0.3, -1.5, -4.5], [1.4, -0.4, -3.9], 0x80ff_ff30, 3.0);
        s.debug.string([-1.6, 1.4, -3.0], [-0.2, 0.9, -3.5], 2.5);
        s.debug.string([-0.2, 0.9, -3.5], [1.4, 1.2, -4.0], 2.5);
        // Behind the eyes, then in front of them.
        s.debug.line(Layer::Depth, [0.4, -0.3, 1.0], [0.6, 0.6, -4.0], 0xff20_c0ff, 4.0);
        let cells = [([-1, 0, -4], 1), ([0, 0, -5], 2)];
        s.debug.show_air.show(cells.map(|(block, kind)| CellInstance { block, kind }).to_vec());
    }),
    ("faces of the debug displays", |s| {
        s.debug.filled_cuboid([-1.4, -1.0, -4.6], [-0.2, 0.3, -3.8], 0x4030_c0c0);
        s.debug.filled_cuboid([-0.8, -0.6, -4.0], [0.9, 1.0, -3.2], 0x60ff_c0c0);
    }),
    ("traces in front of everything", |s| {
        s.debug.filled_cuboid([-1.4, -1.0, -3.0], [1.4, 1.0, -2.8], 0xff30_c0c0);
        s.debug.line(Layer::Front, [-2.0, 1.0, -5.0], [2.0, 0.6, -5.0], 0xff30_ff30, 2.0);
        s.debug.line(Layer::Front, [-2.0, -0.4, -5.0], [2.0, 0.8, -5.0], 0x6030_30ff, 5.0);
    }),
    ("crosshair", |s| {
        s.debug.filled_cuboid([-1.0, -1.0, -2.0], [1.0, 1.0, -1.8], 0xff30_c0c0);
        s.debug.add_crosshair(35.0, 25.0, 6);
    }),
    ("border of the world", |s| {
        let wall = &mut s.weather.wall;
        let sides = [[[-3.0, -6.0], [3.0, -6.0]], [[-3.0, -2.0], [-3.0, -6.0]], [[3.0, -6.0], [3.0, -2.0]]];
        for (side, [a, b]) in sides.into_iter().enumerate() {
            let corner = |[x, z]: [f32; 2], y: f32, u: f32| WallVert { pos: [x, y, z], uv: [u, 1.0 - y] };
            let corners = [corner(a, -3.0, 0.0), corner(b, -3.0, 3.0), corner(b, 3.0, 3.0), corner(a, 3.0, 0.0)];
            for (at, i) in [0, 1, 2, 0, 2, 3].into_iter().enumerate() {
                wall.verts[side * 6 + at] = corners[i];
            }
        }
        wall.dirty = true;
        wall.order = vec![2, 0, 1];
        wall.frame = WallFrame { off: [0.5, 0.25, 0.3, 0.0], color: [0.25, 0.8, 1.0, 0.6] };
    }),
];

#[test]
fn a_pack_that_changes_nothing_draws_our_small_things() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "small-things");
    let shaders = accepted_pack(&install, &folder);
    let assets = over(&install, &folder);
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, DRAWN).expect("small things");
        let target = Target::new(&device, &queue, test_projection(), Vec3::ZERO);
        let mut scene = Scene::new((&device, &queue), &target, &assets);
        let mut show = |fill: Option<fn(&mut Scene)>, by_packs: bool| {
            let mut up = Uploader::new(&device, true);
            scene.clear();
            if let Some(fill) = fill {
                fill(&mut scene);
            }
            scene.upload(&device, &queue, &mut up);
            // Age of the world of the portals of the scene.
            let values = FrameValues { size: (SIZE, SIZE), game_time: 996, ..Default::default() };
            packs.begin(&values, None);
            scene.record(&mut packs, &target);
            packs.draws.upload(&queue, &mut up);
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = target.pass(&mut encoder, true);
                if by_packs { scene.by_packs(&packs, &mut pass) } else { scene.ours(&mut pass) }
            }
            target.read(&device, &queue, &mut up, encoder)
        };
        let nothing = show(None, false);
        assert_eq!(unlike(&nothing, &show(None, true), 0), 0, "{backend:?}: an empty frame shows something");
        let mut wrong = Vec::new();
        for (name, fill) in CASES {
            let (expected, found) = (show(Some(*fill), false), show(Some(*fill), true));
            let shown = unlike(&expected, &nothing, 4);
            let (far, near) = (unlike(&found, &expected, 16), unlike(&found, &expected, 2));
            eprintln!("{backend:?}, {name}: {shown} pixels show it, {near} not alike, {far} far apart");
            if shown < 100 || far > 5 || near > 20 {
                wrong.push(*name);
            }
        }
        assert!(wrong.is_empty(), "{backend:?}: {wrong:?}");
    }
}

/// The clouds of the game from below, from inside and from above, detailed and flat, in the fog of the clouds.
#[test]
fn a_pack_that_changes_nothing_draws_our_clouds() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "clouds");
    let shaders = accepted_pack(&install, &folder);
    let clouds = image(&over(&install, &folder), "environment/clouds");
    let blank = |_| Image { width: 2, height: 2, rgba: vec![255; 16] };
    let assets = SkyAssets { celestial: (0..10).map(blank).collect(), clouds: Some(clouds), end_sky: None };
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Clouds]).expect("clouds");
        let target = Target::new(&device, &queue, test_projection(), Vec3::ZERO);
        let mut sky = Sky::new(&device, &queue, FORMAT, &assets);
        for (name, height, flat, down) in [
            ("from below", 150.0, false, -0.5),
            ("from below, flat", 150.0, true, -0.5),
            ("from inside", 194.0, false, 0.1),
            ("from above", 230.0, false, 0.6),
            ("from above, flat", 230.0, true, 0.6),
        ] {
            let rotation = Mat4::from_rotation_x(down) * Mat4::from_rotation_y(0.7);
            let cloud_end = 400.0;
            let shown = CloudFrame {
                color: [1.0, 0.9, 0.8, 0.8],
                height: 192.33,
                game_time: 4321,
                pt: 0.25,
                range_chunks: 32,
                cloud_end,
                flat,
            };
            let bodies = SkyFrame {
                end: None,
                sun_deg: 0.0,
                moon_deg: 0.0,
                star_deg: 0.0,
                star_brightness: 0.0,
                rain: 0.0,
                moon_phase: 0,
                sunrise: [0.0; 4],
                clouds: Some(shown),
            };
            let mut show = |by_packs: Option<bool>| {
                let mut up = Uploader::new(&device, true);
                let seen = test_projection() * rotation;
                sky.prepare(&device, &queue, &mut up, seen, &bodies, false, [1234.5, height, -987.0]);
                packs.begin(&FrameValues { size: (SIZE, SIZE), ..Default::default() }, None);
                packs.draws.set(Block::Projection(test_projection()));
                let fog = rc_env::Fog { cloud_end, ..NO_FOG };
                packs.record_clouds((&device, &queue), &View { rotation, eye: Vec3::ZERO, fog: &fog }, &sky);
                packs.draws.upload(&queue, &mut up);
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = target.pass(&mut encoder, true);
                    match by_packs {
                        Some(true) => packs.draws.replay(Family::Clouds, Place::Translucent, &mut pass),
                        Some(false) => sky.draw_clouds(&mut pass),
                        None => {}
                    }
                }
                target.read(&device, &queue, &mut up, encoder)
            };
            let [nothing, expected, found] = [None, Some(false), Some(true)].map(&mut show);
            let (shown, near) = (unlike(&expected, &nothing, 4), unlike(&found, &expected, 1));
            eprintln!("{backend:?}, {name}: {shown} pixels show clouds, {near} not alike");
            assert!(shown > 2000 && near * 1000 <= shown, "{backend:?}, {name}: {near} of {shown} pixels unlike");
        }
    }
}

/// One cloud, three cells to the east and two to the north of the one above the eyes: three bytes a face.
#[test]
fn a_face_of_a_cloud_is_three_bytes() {
    let mut rgba = vec![0; 16 * 16 * 4];
    let (x, z) = (3, 16 - 2);
    rgba[(z * 16 + x) * 4 + 3] = 255;
    let map = CloudMap::from_rgba(16, 16, &rgba);
    let bytes = |side, flat| cloud_bytes(&map, &CloudKey { cx: 0, cz: 0, side, radius: 5, flat });
    // Half of 3, half of -2; the bit of the half that is left; the face.
    const ODD: i8 = i8::MIN;
    let face = |direction: i8| [1, -1, ODD | direction];
    let (down, up, south, west) = (face(0), face(1), face(3), face(4));
    assert_eq!(bytes(CloudSide::Below, false), [down, south, west].concat());
    assert_eq!(bytes(CloudSide::Above, false), [up, south, west].concat());
    assert_eq!(bytes(CloudSide::Inside, false), [up, down, south, west].concat());
    assert_eq!(bytes(CloudSide::Below, true), face(32));

    // Right above the eyes: its six faces again, seen from inside.
    let above = CloudKey { cx: 3, cz: -2, side: CloudSide::Inside, radius: 5, flat: false };
    let inside: Vec<i8> = (0..6).flat_map(|direction| [0, 0, 16 | direction]).collect();
    assert!(cloud_bytes(&map, &above).ends_with(&inside));
}

/// Each end twice, with the way of the line.
#[test]
fn a_line_is_four_vertices() {
    let (a, b) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 7.0));
    let red = [255, 0, 0, 255];
    let found = line(a, b, [Vec3::Z, Vec3::NEG_Z], red, 2.5);
    let seen = found.map(|v| (v.position, v.normal, v.color, v.line_width));
    let start = ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], red, 2.5);
    let end = ([1.0, 2.0, 7.0], [0.0, 0.0, -1.0], red, 2.5);
    assert_eq!(seen, [start, start, end, end]);

    // The twelve edges of a box have eight corners, each on three of them.
    let edges = box_edges([0.0; 3], [1.0, 2.0, 3.0]);
    for corner in 0..8 {
        let corner = [0, 1, 2].map(|axis| if corner >> axis & 1 == 1 { [1.0, 2.0, 3.0][axis] } else { 0.0 });
        assert_eq!(edges.as_flattened().iter().filter(|end| **end == corner).count(), 3, "{corner:?}");
    }
    let one_axis = |[a, b]: &[[f32; 3]; 2]| (0..3).filter(|axis| a[*axis] != b[*axis]).count() == 1;
    assert!(edges.iter().all(one_axis));
}

/// Each step of a leash has one colour, dark or light in turn: the program of the game does not mix them.
#[test]
fn the_bands_of_a_leash_are_the_game_s() {
    let mut rope = Vec::new();
    let ends = Rope { start: [0.0, 5.0, 0.0], end: [24.0, 5.0, 0.0], sag: false };
    geometry(&ends, [(15, 15); 2], [0, 0], &mut rope);
    assert_eq!(rope.len(), ROPE_VERTICES);
    let (dark, light) = ([89, 71, 53, 255], [127, 102, 76, 255]);
    // By the first corner of each triangle: 24 steps there, the turn, 24 steps back.
    let colors: Vec<[u8; 4]> = rope.chunks(3).map(|triangle| triangle[0].color.to_le_bytes()).collect();
    for (band, colors) in colors.chunks(2).enumerate() {
        let expected = match band {
            // From step 0 to step 23, then the turn at step 24.
            0..=24 if band % 2 == 0 => dark,
            0..=24 => light,
            // Back from step 24, light on this side.
            _ if band % 2 == 0 => dark,
            _ => light,
        };
        assert_eq!(colors, [expected; 2], "band {band}");
    }

    // The strip that the pipeline of the game draws gives the same triangles, from the same corners.
    let corners: Vec<_> = strip(&rope).copied().collect();
    assert_eq!(corners.len(), 100);
    for (n, triangle) in rope.chunks(3).enumerate() {
        let [a, b, c] = if n % 2 == 0 { [n, n + 1, n + 2] } else { [n, n + 2, n + 1] };
        let of_strip = [a, b, c].map(|i| (corners[i].pos, corners[i].color));
        let ours = [0, 1, 2].map(|i| (triangle[i].pos, triangle[i].color));
        // The triangles that end a pair come in the other order: the same corners.
        assert_eq!(ours[0], of_strip[0], "triangle {n}");
        assert!(ours.iter().all(|corner| of_strip.contains(corner)), "triangle {n}");
    }
}

/// The images of the beams and of the portals are all in the game: white in their place would show.
#[test]
fn the_images_of_beams_and_portals_are_found() {
    let Some(install) = installed() else { return };
    let assets = over(&install, &witness_pack(&install, "beam-images"));
    let [beacon, gateway, sky, portal] = crate::block_fx::images(&assets);
    for (name, found) in [("beacon", &beacon), ("gateway", &gateway), ("sky", &sky), ("portal", &portal)] {
        assert!(found.width > 1, "{name}");
        assert!(found.rgba.as_chunks::<4>().0.iter().any(|texel| texel[..3] != [255; 3]), "{name}");
    }
    assert!(sky.rgba == image(&assets, "environment/end_sky").rgba);
}

/// In high contrast the outline goes with the solids, before the water, even around a translucent block.
#[test]
fn a_high_contrast_outline_goes_with_the_solids() {
    for (_, device, queue) in cards() {
        let target = Target::new(&device, &queue, test_projection(), Vec3::ZERO);
        let mut outline = Outline::new(&device, &target.cam_layout, FORMAT);
        let block = [Aabb { min: [0.0; 3], max: [1.0; 3] }];
        for (high_contrast, translucent, with_the_solids) in
            [(false, false, true), (false, true, false), (true, false, true), (true, true, true)]
        {
            outline.high_contrast = high_contrast;
            outline.set(Some((0, &block, [-0.5, -0.5, -4.0], translucent)));
            let lit = [false, true].map(|late| {
                let mut up = Uploader::new(&device, true);
                outline.upload(&queue, &mut up, (SIZE, SIZE));
                let mut encoder = device.create_command_encoder(&Default::default());
                outline.draw(&mut target.pass(&mut encoder, true), late);
                crate::glyph_pool::tests::lit_pixels(&target.read(&device, &queue, &mut up, encoder)) > 0
            });
            let case = format!("high contrast {high_contrast}, translucent {translucent}");
            assert_eq!(lit, [with_the_solids, !with_the_solids], "{case}");
        }
    }
}

/// A point of the debug displays is a square of pixels, one on DX12, which has no size of points.
#[test]
fn a_pack_draws_the_points() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "points");
    let shaders = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Debug]).expect("points");
        let target = Target::new(&device, &queue, test_projection(), Vec3::ZERO);
        let mut debug = DebugLines::new(&device, &target.cam_layout, FORMAT);
        debug.point(Layer::Depth, [0.01, 0.01, -3.0], 0xffff_8000, 8.0);
        let mut up = Uploader::new(&device, true);
        packs.begin(&FrameValues { size: (SIZE, SIZE), ..Default::default() }, None);
        packs.draws.set(Block::Projection(test_projection()));
        packs.record_debug(&View { rotation: Mat4::IDENTITY, eye: Vec3::ZERO, fog: &NO_FOG }, &debug);
        packs.draws.upload(&queue, &mut up);
        let mut encoder = device.create_command_encoder(&Default::default());
        packs.draws.replay(Family::Debug, Place::Traces, &mut target.pass(&mut encoder, true));
        let found = target.read(&device, &queue, &mut up, encoder);
        let texels = found.as_chunks::<4>().0.iter().enumerate();
        let lit: Vec<usize> = texels.filter(|(_, texel)| **texel == [255, 128, 0, 255]).map(|(at, _)| at).collect();
        // Its place: 128.6, 127.4.
        let expected = if backend == wgpu::Backend::Dx12 { (128..129, 127..128) } else { (125..133, 123..131) };
        let side = SIZE as usize;
        let square = expected.1.flat_map(|y: usize| expected.0.clone().map(move |x| y * side + x));
        assert_eq!(lit, square.collect::<Vec<_>>(), "{backend:?}");
    }
}

/// The cracks of a block entity's model carry its light, those of the other blocks the whole one.
#[test]
fn the_cracks_of_a_model_have_its_light() {
    let Some(install) = installed() else { return };
    let vertex = "#version 330
#extension GL_ARB_separate_shader_objects : require
#include <minecraft:projection.glsl>
layout(location = 0) in vec3 Position;
layout(location = 3) in ivec2 UV2;
layout(location = 0) out vec2 light;
void main() {
    gl_Position = ProjMat * vec4(Position, 1.0);
    light = vec2(UV2) / 240.0;
}
";
    let fragment = "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(location = 0) in vec2 light;
layout(location = 0) out vec4 shown;
void main() { shown = vec4(light, 0.0, 1.0); }
";
    let programs = [("rendertype_crumbling.vsh", vertex), ("rendertype_crumbling.fsh", fragment)];
    let folder = pack("crack-light", &programs);
    let shaders = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Cracks]).expect("cracks");
        let target = Target::new(&device, &queue, test_projection(), Vec3::ZERO);
        let mut scene = Scene::new((&device, &queue), &target, &over(&install, &folder));
        scene.clear();
        // The cracks double what is behind them, times their colour.
        scene.debug.filled_cuboid([-6.0, -6.0, -9.0], [6.0, 6.0, -8.0], 0xff40_4040);
        let face = |x: f32, light: u32, translucent: bool| ModelFace {
            pos: [0; 3],
            corners: [[x, -0.5], [x + 1.0, -0.5], [x + 1.0, 0.5], [x, 0.5]].map(|[x, y]| Vec3::new(x, y, -5.0)),
            normal: Vec3::Z,
            stage: 4,
            light,
            translucent,
        };
        let model_faces = [face(-1.5, 240 | 48 << 8, false), face(0.5, 48 | 144 << 8, false), face(-0.5, 144, true)];
        let blocks = [CrackedBlock { pos: [0, 1, -6], state: 0, stage: 4 }];
        let cracked = Cracked { blocks: &blocks, model_faces: &model_faces };
        scene.cracks.set_blocks(&crate::crack::tests::test_models(), &VersionData::default(), cracked, [0; 2]);
        let mut up = Uploader::new(&device, true);
        scene.upload(&device, &queue, &mut up);
        packs.begin(&FrameValues { size: (SIZE, SIZE), ..Default::default() }, None);
        scene.record(&mut packs, &target);
        packs.draws.upload(&queue, &mut up);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = target.pass(&mut encoder, true);
            scene.debug.draw(&mut pass, Layer::Depth);
            packs.draws.replay(Family::Cracks, Place::Solid, &mut pass);
            packs.draws.replay(Family::Cracks, Place::OnModels, &mut pass);
            packs.draws.replay(Family::Cracks, Place::Translucent, &mut pass);
        }
        let image = target.read(&device, &queue, &mut up, encoder);
        // In the middle of the block, then of each face.
        for ([x, y], expected) in
            [([146, 74], [128, 128, 0]), ([92, 128], [128, 26, 0]), ([164, 128], [26, 77, 0]), ([128, 128], [77, 0, 0])]
        {
            let found = &image[(y * SIZE as usize + x) * 4..][..3];
            let alike = found.iter().zip(expected).all(|(a, b): (&u8, u8)| a.abs_diff(b) <= 2);
            assert!(alike, "{backend:?}, {x} {y}: {found:?}, not {expected:?}");
        }
    }
}

/// The faces of the clouds stay on the card as long as they are the same.
#[test]
fn the_faces_of_the_clouds_are_kept() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "kept-clouds");
    let shaders = accepted_pack(&install, &folder);
    let clouds = image(&over(&install, &folder), "environment/clouds");
    let map = Arc::new(CloudMap::from_rgba(clouds.width as usize, clouds.height as usize, &clouds.rgba));
    for (backend, device, queue) in cards() {
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Clouds]).expect("clouds");
        let key = |cx, side| CloudKey { cx, cz: 0, side, radius: 8, flat: false };
        let mut kept = |key| packs.keep_clouds((&device, &queue), &map, key);
        let (faces, first) = kept(key(0, CloudSide::Below));
        assert!(faces > 10, "{backend:?}");
        assert!(kept(key(0, CloudSide::Below)) == (faces, first.clone()), "{backend:?}: made again");
        assert!(kept(key(1, CloudSide::Below)).1 != first, "{backend:?}: another cell");
        assert!(kept(key(1, CloudSide::Above)).1 != first, "{backend:?}: another side");
    }
}
