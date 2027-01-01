//! The interface and the panorama drawn with the shaders of packs: the faces that are recorded, corner by corner, then
//! drawings by the card, on Vulkan and on DX12, compared with ours pixel by pixel.

use rc_assets::gui::GuiAtlas;
use rc_assets::texture::Image;
use rc_data::Install;
use wgpu::util::DeviceExt;

use super::draws::Layer;
use super::gui::PackImages;
use super::pipelines::{DRAWN, Family, PackShaders};
use super::tests::{installed, over, witness_pack, write};
use super::tests_ecarts_sh09::{accepted_pack, pack};
use super::tests_ecarts_sh13::{cards, cards_within};
use super::uniforms::FrameValues;
use super::vertices::Vertex;
use super::*;
use crate::front::{Front, LoadReason};
use crate::gui::game_faces::Recorded;
use crate::gui::tests_opt::{ALL, Env, H, W, diff_at, factor, gui_with_item_models, on_seam, scene};
use crate::gui::{Blend, Gui};
use crate::options::{Options, Val};
use crate::overlays::{GuiOverlay, Overlays};
use crate::panorama::{Panorama, PanoramaAssets};
use crate::render::upload::Uploader;

pub(super) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const WHITE: [u8; 4] = [255; 4];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
/// What a drawing starts from.
pub(super) const BEHIND: [u8; 4] = [51, 102, 153, 255];
const OVERLAYS: [&str; 6] = [
    "minecraft:misc/vignette",
    "minecraft:misc/nausea",
    "minecraft:misc/spyglass_scope",
    "minecraft:misc/pumpkinblur",
    "minecraft:misc/powder_snow_outline",
    "minecraft:gui/title/background/panorama_overlay",
];

pub(super) type Card = (wgpu::Backend, wgpu::Device, wgpu::Queue);

pub(super) fn game(install: &Install) -> Assets {
    Assets::for_install(&install.client_jar, &[], None).expect("game")
}

fn images(assets: &Assets, shaders: &PackShaderSources, drawn: &[Family]) -> Option<PackImages> {
    let settings = atlas::settings(&Default::default(), 16384);
    let others = OVERLAYS.map(String::from);
    PackImages::load(assets, shaders, drawn, settings, (&GuiAtlas::load(assets), &others)).expect("images")
}

/// An interface of ours, with the icon of a sword.
pub(super) fn our_gui(env: &Env) -> Gui {
    let sword = rc_assets::item::ItemModels::load(&env.assets, ["minecraft:diamond_sword"]);
    gui_with_item_models(env, ALL, Some(sword))
}

/// An interface drawn with the shaders of packs.
pub(super) struct Screen {
    pub env: Env,
    pub gui: Gui,
    pub packs: PackShaders,
    pub up: Uploader,
}

impl Screen {
    pub fn new((_, device, queue): &Card, assets: Assets, shaders: &PackShaderSources, drawn: &[Family]) -> Screen {
        let env = Env { device: device.clone(), queue: queue.clone(), assets };
        let mut gui = our_gui(&env);
        let images = images(&env.assets, shaders, drawn).expect("the interface is replaced");
        let (packs, left_out) = PackShaders::new(device, shaders, FORMAT, drawn);
        assert_eq!(left_out, BTreeSet::new());
        let mut packs = packs.expect("families");
        let left_out = packs.load_atlases((device, queue), &shaders.replaced, images.atlases, images.settings);
        assert_eq!(left_out, BTreeSet::new());
        assert!(packs.atlases.is_some());
        let given = [Family::Interface, Family::InterfaceText, Family::Portals, Family::WorldText];
        let given = given.map(|family| packs.families.contains_key(&family));
        gui.give_to_packs(queue, &images.alone, packs.atlases.as_ref(), given);
        Screen { env, gui, packs, up: Uploader::new(device, true) }
    }

    /// What the frame made by `draw`, two pixels to a unit, gives to the packs.
    pub fn faces(&mut self, draw: impl FnOnce(&mut Gui)) -> Vec<Recorded> {
        self.gui.scale_option = 2;
        self.gui.begin(W, H);
        draw(&mut self.gui);
        self.gui.upload(&self.env.device, &self.env.queue, &mut self.up);
        self.gui.recorded_faces()
    }

    fn names(&mut self, draw: impl FnOnce(&mut Gui)) -> Vec<&'static str> {
        self.faces(draw).into_iter().map(|(name, ..)| name).collect()
    }

    /// The frame begun in `gui`, and how many times the overlays and the models were called for.
    pub fn draw(&mut self) -> (Vec<u8>, [u32; 2]) {
        self.draw_with(None)
    }

    /// The same with these models.
    fn draw_with(&mut self, sheet: Option<&Sheet>) -> (Vec<u8>, [u32; 2]) {
        let Screen { env: Env { device, queue, .. }, gui, packs, up, .. } = self;
        gui.upload(device, queue, up);
        let values = FrameValues { size: (W, H), ..Default::default() };
        packs.begin(&values, None);
        gui.record_game_faces(packs, &values);
        packs.draws.upload(queue, up);
        draw_icons(device, queue, gui, up);
        let (mut overlays, models) = (0, std::cell::Cell::new(0));
        let draw_models = |pass: &mut wgpu::RenderPass<'_>| {
            models.set(models.get() + 1);
            if let Some(sheet) = sheet {
                sheet.draw(pass);
            }
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        gui.encode_asides(&mut encoder, Some(&packs.draws), draw_models);
        up.submit(queue, encoder.finish());
        let image = picture(device, queue, up, |pass| {
            for after in [false, true] {
                gui.draw_among_faces(pass, after, Some(&packs.draws), |_| overlays += 1, draw_models);
            }
        });
        (image, [overlays, models.get()])
    }
}

/// Stands for the models of the screens: half see-through over the whole screen, with a colour that tells the place.
struct Sheet(wgpu::RenderPipeline);

impl Sheet {
    fn new(device: &wgpu::Device) -> Sheet {
        let text = "
            struct Out { @builtin(position) at: vec4<f32>, @location(0) place: vec2<f32> }
            @vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
                let place = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0;
                return Out(vec4<f32>(place * 2.0 - 1.0, 0.5, 1.0), place);
            }
            @fragment fn fs(o: Out) -> @location(0) vec4<f32> { return vec4<f32>(o.place, 0.0, 0.5); }
        ";
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(text.into()),
        });
        Sheet(device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        }))
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.0);
        pass.draw(0..3, 0..1);
    }
}

fn draw_icons(device: &wgpu::Device, queue: &wgpu::Queue, gui: &mut Gui, up: &mut Uploader) {
    let mut encoder = device.create_command_encoder(&Default::default());
    gui.encode_items(queue, up, &mut encoder, None, None);
    up.submit(queue, encoder.finish());
}

/// Our way.
pub(super) fn draw_ours(env: &Env, gui: &mut Gui, up: &mut Uploader) -> Vec<u8> {
    draw_ours_with(env, gui, up, None)
}

fn draw_ours_with(env: &Env, gui: &mut Gui, up: &mut Uploader, sheet: Option<&Sheet>) -> Vec<u8> {
    gui.upload(&env.device, &env.queue, up);
    draw_icons(&env.device, &env.queue, gui, up);
    picture(&env.device, &env.queue, up, |pass| {
        for after in [false, true] {
            gui.draw_among_faces(
                pass,
                after,
                None,
                |_| {},
                |pass| sheet.into_iter().for_each(|sheet| sheet.draw(pass)),
            );
        }
    })
}

/// Texels of an image of `W` by `H`, [`BEHIND`] at first, in which `draw` draws like in the frame.
fn picture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    up: &mut Uploader,
    draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
) -> Vec<u8> {
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let color = texture(FORMAT, drawn | wgpu::TextureUsages::COPY_SRC);
    let depth = texture(wgpu::TextureFormat::Depth32Float, drawn);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let [r, g, b, a] = BEHIND.map(|c| f64::from(c) / 255.0);
        let behind = wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: behind, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth.create_view(&Default::default()),
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        draw(&mut pass);
    }
    let copy = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(W * H * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    // A row is a multiple of the alignment that copies want.
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: None };
    let to = wgpu::TexelCopyBufferInfo { buffer: &copy, layout };
    encoder.copy_texture_to_buffer(color.as_image_copy(), to, color.size());
    up.submit(queue, encoder.finish());
    copy.map_async(wgpu::MapMode::Read, .., |result| result.expect("mapped"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("drawn");
    copy.get_mapped_range(..).expect("mapped").to_vec()
}

pub(super) fn texel(image: &[u8], x: u32, y: u32) -> [u8; 4] {
    image.as_chunks().0[(y * W + x) as usize]
}

/// Pixels with a channel further than `limit`.
fn far(found: &[u8], expected: &[u8], limit: u8) -> Vec<(u32, u32)> {
    let far = |&(x, y): &(u32, u32)| {
        let (a, b) = (texel(found, x, y), texel(expected, x, y));
        a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > limit)
    };
    diff_at(found, expected).into_iter().filter(far).collect()
}

/// The pixels that `counts` keeps are within `limit` in every channel.
#[track_caller]
pub(super) fn assert_near(what: &str, found: &[u8], expected: &[u8], limit: u8, counts: impl Fn(u32, u32) -> bool) {
    let far: Vec<(u32, u32)> = far(found, expected, limit).into_iter().filter(|(x, y)| counts(*x, *y)).collect();
    if let Some(&(x, y)) = far.first() {
        let (a, b) = (texel(found, x, y), texel(expected, x, y));
        let all = crate::gui::tests_opt::where_diff(&far);
        panic!("{what}: {} pixels away, {all}: {a:?} instead of {b:?}", far.len());
    }
}

/// Every kind of thing that the interface shows, at every scale: the programs of the game draw what ours draw, each
/// text between the same shapes, and the overlays and the models are called for once, in their place.
#[test]
fn the_programs_of_the_game_draw_the_same_interface() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "interface"));
    // The sky of the End is not compared to the pixel: `the_sky_of_the_end_goes_to_the_portals`.
    let drawn: Vec<Family> = DRAWN.iter().copied().filter(|family| *family != Family::Portals).collect();
    for card in cards() {
        let mut theirs = Screen::new(&card, game(&install), &shaders, &drawn);
        let mut ours = our_gui(&theirs.env);
        for (scale, frame) in (1..=6).flat_map(|scale| [(scale, 0), (scale, 1)]) {
            let tiles = scene(&mut ours, &card.2, scale, frame);
            scene(&mut theirs.gui, &card.2, scale, frame);
            let (found, calls) = theirs.draw();
            assert_eq!(calls, [1, 1], "{:?}, scale {scale}: overlays and models", card.0);
            assert!(theirs.gui.recorded_faces().len() > 20);
            let expected = draw_ours(&theirs.env, &mut ours, &mut theirs.up);
            let k = factor(&ours);
            // Where two tiles meet on the very center of a pixel, either is right.
            let what = format!("{:?}, scale {scale}, frame {frame}", card.0);
            assert_near(&what, &found, &expected, 2, |x, y| !on_seam(&tiles, k, x, y));
        }
    }
}

/// Icons of items, which the frame has drawn itself, and parts of a sprite that has borders.
#[test]
fn icons_and_parts_of_sprites_are_drawn_like_ours() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "icons"));
    let sword = rc_assets::item::Layer {
        model: 0,
        tints: Default::default(),
        local: rc_assets::item::scale([1.0; 3]),
        glint: 0,
        special: 0,
    };
    for card in cards() {
        let mut theirs = Screen::new(&card, game(&install), &shaders, DRAWN);
        let mut ours = our_gui(&theirs.env);
        let draw = |gui: &mut Gui| {
            gui.scale_option = 2;
            gui.begin(W, H);
            let layers = std::slice::from_ref(&sword);
            gui.item(1, layers, 10.0, 10.0, 0.0);
            // At a size at which no texel ends on the center of a pixel: ours would show the other one.
            gui.item(1, layers, 40.0, 10.0, 1.7);
            gui.item_scaled(1, layers, 70.0, 10.0, 2.0);
            gui.set_clip(Some([110.0, 14.0, 118.0, 20.0]));
            gui.item(1, layers, 110.0, 10.0, 0.0);
            gui.set_clip(None);
            for (i, from) in [0.0, 60.0, 90.0].into_iter().enumerate() {
                gui.sprite_region("widget/button", 98.0, 20.0, from, 2.0, 10.0, 50.0 + i as f32 * 30.0, 8.0, 16.0);
            }
            gui.sprite("widget/button", 200.0, 50.0, 98.0, 20.0, 0xffff_ffff);
        };
        draw(&mut ours);
        let expected = draw_ours(&theirs.env, &mut ours, &mut theirs.up);
        draw(&mut theirs.gui);
        let (found, _) = theirs.draw();
        assert_near(&format!("{:?}", card.0), &found, &expected, 2, |_, _| true);
        let seen = |x: u32, y: u32| {
            (y..y + 32)
                .flat_map(|y| (x..x + 32).map(move |x| (x, y)))
                .filter(|&(x, y)| texel(&found, x, y) != BEHIND)
                .count()
        };
        assert!(seen(20, 20) > 100, "{:?}: no icon", card.0);
        assert!((1..seen(20, 20) / 2).contains(&seen(220, 20)), "{:?}: a part of it", card.0);
        // The button has borders that do not stretch: its parts are those of the whole one, at the same places.
        for image in [&found, &expected] {
            for (i, from) in [0, 60, 90].into_iter().enumerate() {
                let (part, whole) = ((20, 100 + i as u32 * 60), (400 + from * 2, 104));
                let at = |(left, top): (u32, u32), x: u32, y: u32| texel(image, left + x, top + y);
                let same = |x, y| at(part, x, y) == at(whole, x, y);
                assert!((0..32).all(|y| (0..16).all(|x| same(x, y))), "{:?}: from {from}", card.0);
            }
        }
    }
}

pub(super) fn corners(face: &[Vertex]) -> [[f32; 2]; 4] {
    assert_eq!(face.len(), 4);
    std::array::from_fn(|i| [face[i].position[0], face[i].position[1]])
}

/// Corners of a face from the top left one, down first.
pub(super) fn around([left, top, width, height]: [f32; 4]) -> [[f32; 2]; 4] {
    let (right, bottom) = (left + width, top + height);
    [[left, top], [left, bottom], [right, bottom], [right, top]]
}

/// Of the image at `place`, the part from its fractions `[left, top, right, bottom]`, in the order of the corners.
fn part([l, t, r, b]: [f32; 4], [left, top, right, bottom]: [f32; 4]) -> [[f32; 2]; 4] {
    let (u, v) = (|f: f32| l + (r - l) * f, |f: f32| t + (b - t) * f);
    [[u(left), v(top)], [u(left), v(bottom)], [u(right), v(bottom)], [u(right), v(top)]]
}

const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// The game counts the corners of a filled rectangle from the bottom right one, of all others from the top left one. Its
/// colours have 8 bits: a constant is kept, a computed one is rounded down.
#[test]
fn faces_have_the_corners_and_the_colours_of_the_game() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "faces"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);

    let found = screen.faces(|g| {
        g.fill(10.0, 20.0, 40.0, 25.0, 0x8012_3456);
        // Whichever way it is given.
        g.fill(40.0, 25.0, 10.0, 20.0, 0xff00_0001);
        g.fill_gradient(1.0, 2.0, 5.0, 8.0, 0x4011_2233, 0x80aa_bbcc);
    });
    let [("gui_default", None, face)] = found.as_slice() else {
        panic!("one draw for all that follows and looks alike")
    };
    assert_eq!(face.len(), 12);
    let from_the_bottom = [[40.0, 25.0], [40.0, 20.0], [10.0, 20.0], [10.0, 25.0]];
    assert_eq!(corners(&face[..4]), from_the_bottom);
    assert_eq!(corners(&face[4..8]), from_the_bottom);
    assert!(face[..4].iter().all(|v| v.color == [0x12, 0x34, 0x56, 0x80]));
    assert_eq!(face[4].color, [0, 0, 1, 255]);
    assert_eq!(corners(&face[8..]), around([1.0, 2.0, 4.0, 6.0]));
    let (top, bottom) = ([0x11, 0x22, 0x33, 0x40], [0xaa, 0xbb, 0xcc, 0x80]);
    assert_eq!([8, 9, 10, 11].map(|i| face[i].color), [top, bottom, bottom, top]);

    // 0.3 is 76.5 of 255.
    let found = screen.faces(|g| g.vignette_rgb([0.3, 0.0, 1.0]));
    let [("gui_vignette", None, face)] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!(face[0].color, [76, 0, 255, 255]);
    assert_eq!(corners(face), around([0.0, 0.0, 800.0, 450.0]));
    assert_eq!([0, 1, 2, 3].map(|i| face[i].uv), part(WHOLE, WHOLE));

    let names = screen.names(|g| {
        for blend in [Blend::Invert, Blend::Additive, Blend::AdditiveAlpha, Blend::Opaque, Blend::Premultiplied] {
            g.stratum(blend);
            g.sprite("container/slot", 0.0, 0.0, 18.0, 18.0, 0xffff_ffff);
        }
        g.text_highlight(0.0, 0.0, 9.0, 9.0, true);
    });
    let expected = [
        "gui_crosshair",
        "gui_nausea_overlay",
        "gui_mojang_logo",
        "gui_opaque_textured_background",
        "gui_textured",
        "gui_invert",
        "gui_text_highlight",
    ];
    assert_eq!(names, expected);
}

/// The parts of a sprite with borders, the tiles, a background that repeats and a part of a sprite: where each face is and
/// what it shows, in the order of the game.
#[test]
fn sprites_are_cut_like_in_the_game() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "sprites"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
    let mut check = |name: &str, draw: &dyn Fn(&mut Gui), expected: &[([f32; 4], [f32; 4])]| {
        let found = screen.faces(draw);
        let found: Vec<[Vertex; 4]> = found
            .iter()
            .flat_map(|(pipeline, _, face)| {
                assert_eq!(*pipeline, "gui_textured");
                face.as_chunks::<4>().0.to_vec()
            })
            .collect();
        let at: Vec<[[f32; 2]; 4]> = found.iter().map(|face| corners(face)).collect();
        assert_eq!(at, expected.iter().map(|(at, _)| around(*at)).collect::<Vec<_>>(), "{name}");
        let place = screen.gui.place_of(name);
        for (face, (at, cut)) in found.iter().zip(expected) {
            let expected = part(place, *cut);
            let near = |i: usize| (0..2).all(|axis| (face[i].uv[axis] - expected[i][axis]).abs() < 1e-6);
            assert!((0..4).all(near), "{name} at {at:?}: {face:?} instead of {expected:?}");
        }
    };
    // 200 by 20 with borders of 3: whole, then only as high, then neither.
    let button = |w: f32, h: f32| move |g: &mut Gui| g.sprite("widget/button", 10.0, 20.0, w, h, 0xffff_ffff);
    check("widget/button", &button(200.0, 20.0), &[([10.0, 20.0, 200.0, 20.0], WHOLE)]);
    let column = |from: f32, to: f32| [from / 200.0, 0.0, to / 200.0, 1.0];
    let narrow = [
        ([10.0, 20.0, 3.0, 20.0], column(0.0, 3.0)),
        ([13.0, 20.0, 44.0, 20.0], column(3.0, 47.0)),
        ([57.0, 20.0, 3.0, 20.0], column(197.0, 200.0)),
    ];
    check("widget/button", &button(50.0, 20.0), &narrow);
    // The inside repeats what is between the borders, 194 by 14.
    let at = |[x, y, w, h]: [f32; 4], [u, v]: [f32; 2]| {
        ([10.0 + x, 20.0 + y, w, h], [u / 200.0, v / 20.0, (u + w) / 200.0, (v + h) / 20.0])
    };
    let large = [
        at([0.0, 0.0, 3.0, 3.0], [0.0, 0.0]),
        at([3.0, 0.0, 194.0, 3.0], [3.0, 0.0]),
        at([197.0, 0.0, 10.0, 3.0], [3.0, 0.0]),
        at([207.0, 0.0, 3.0, 3.0], [197.0, 0.0]),
        at([0.0, 37.0, 3.0, 3.0], [0.0, 17.0]),
        at([3.0, 37.0, 194.0, 3.0], [3.0, 17.0]),
        at([197.0, 37.0, 10.0, 3.0], [3.0, 17.0]),
        at([207.0, 37.0, 3.0, 3.0], [197.0, 17.0]),
        at([0.0, 3.0, 3.0, 14.0], [0.0, 3.0]),
        at([0.0, 17.0, 3.0, 14.0], [0.0, 3.0]),
        at([0.0, 31.0, 3.0, 6.0], [0.0, 3.0]),
        at([3.0, 3.0, 194.0, 14.0], [3.0, 3.0]),
        at([3.0, 17.0, 194.0, 14.0], [3.0, 3.0]),
        at([3.0, 31.0, 194.0, 6.0], [3.0, 3.0]),
        at([197.0, 3.0, 10.0, 14.0], [3.0, 3.0]),
        at([197.0, 17.0, 10.0, 14.0], [3.0, 3.0]),
        at([197.0, 31.0, 10.0, 6.0], [3.0, 3.0]),
        at([207.0, 3.0, 3.0, 14.0], [197.0, 3.0]),
        at([207.0, 17.0, 3.0, 14.0], [197.0, 3.0]),
        at([207.0, 31.0, 3.0, 6.0], [197.0, 3.0]),
    ];
    check("widget/button", &button(210.0, 40.0), &large);
    check("widget/button", &button(0.0, 20.0), &[]);
    let slot = |g: &mut Gui| g.sprite("container/slot", 1.0, 2.0, 18.0, 18.0, 0xffff_ffff);
    check("container/slot", &slot, &[([1.0, 2.0, 18.0, 18.0], WHOLE)]);
    // One face over the whole background: the image repeats by itself.
    let name = "bg/menu_background";
    let background = |g: &mut Gui| g.sprite_tiled(name, 0.0, 0.0, 100.0, 50.0, 32.0, 32.0, 8.0, 40.0);
    check(name, &background, &[([0.0, 0.0, 100.0, 50.0], [0.25, 1.25, 3.375, 2.8125])]);
    let name = "hud/experience_bar_progress";
    let progress = |g: &mut Gui| g.sprite_region(name, 182.0, 5.0, 91.0, 0.0, 5.0, 6.0, 50.0, 5.0);
    check(name, &progress, &[([5.0, 6.0, 50.0, 5.0], [0.5, 0.0, 141.0 / 182.0, 1.0])]);
}

/// Without packs: a border goes to the half of the size in whole units, and what is left between two borders is the inside.
#[test]
fn borders_of_a_small_sprite_stop_at_whole_units() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "small"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
    let mut ours = our_gui(&screen.env);
    ours.scale_option = 2;
    ours.begin(W, H);
    ours.sprite("widget/button", 10.0, 10.0, 5.0, 5.0, 0xffff_ffff);
    // Place, place in the image of 200 by 20, size.
    for (x, u, w) in [(0.0, 0.0, 2.0), (2.0, 2.0, 1.0), (3.0, 198.0, 2.0)] {
        for (y, v, h) in [(0.0, 0.0, 2.0), (2.0, 2.0, 1.0), (3.0, 18.0, 2.0)] {
            ours.sprite_region("widget/button", 200.0, 20.0, u, v, 30.0 + x, 10.0 + y, w, h);
        }
    }
    let image = draw_ours(&screen.env, &mut ours, &mut screen.up);
    let at = |left: u32| -> Vec<[u8; 4]> {
        (20..30).flat_map(|y| (left..left + 10).map(move |x| (x, y))).map(|(x, y)| texel(&image, x, y)).collect()
    };
    assert!(at(60).iter().all(|&texel| texel != BEHIND));
    assert_eq!(at(20), at(60));
}

/// What limits a face is a rectangle of whole units, not a cut of its corners; what it hides is not drawn at all.
#[test]
fn clipping_becomes_the_scissor_of_the_game() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "scissor"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
    let gui = &mut screen.gui;
    gui.scale_option = 2;
    gui.begin(W, H);
    gui.set_clip(Some([10.5, 10.0, 61.2, 500.0]));
    gui.fill(0.0, 0.0, 100.0, 100.0, 0xffff_0000);
    gui.fill(61.0, 10.0, 80.0, 20.0, 0xff00_ff00);
    gui.fill(10.0, 0.0, 60.0, 10.0, 0xff00_ff00);
    gui.pose = 0.5;
    gui.fill(0.0, 0.0, 100.0, 100.0, 0xff00_00ff);
    gui.pose = 1.0;
    gui.set_clip(Some([20.0, 20.0, 20.0, 40.0]));
    gui.fill(0.0, 0.0, 100.0, 100.0, 0xff00_ff00);
    gui.set_clip(None);
    // A part of a sprite with borders: the whole sprite, behind a window.
    gui.sprite_region("widget/button", 98.0, 20.0, 90.0, 0.0, 200.0, 100.0, 8.0, 20.0);
    let (image, _) = screen.draw();
    let found = screen.gui.recorded_faces();
    let [red, blue, button] = found.as_slice() else { panic!("{found:?}") };
    // The width is rounded down, not the right edge: 50 from 10, and no further than the last row of the screen.
    assert_eq!((red.1, corners(&red.2)[2]), (Some([10, 10, 60, 450]), [0.0, 0.0]));
    assert_eq!((blue.1, corners(&blue.2)[0]), (Some([5, 5, 30, 250]), [50.0, 50.0]));
    assert_eq!((button.1, button.2.len()), (Some([200, 100, 208, 120]), 8), "the inside and the border on the right");
    let edges = [((19, 190), false), ((20, 190), true), ((119, 199), true), ((120, 199), false), ((110, 19), false)];
    for ((x, y), inside) in edges {
        assert_eq!(texel(&image, x, y) == RED, inside, "column {x}, row {y}");
    }
}

/// Text of a program of the game that moves the vertices of one colour by half a window to the right.
fn moving(install: &Install, name: &str) -> String {
    ending(install, name, "if (ivec3(round(Color.rgb * 255.0)) == ivec3(10, 20, 30)) gl_Position.x += 1.0;\n")
}

/// A program of the game with something more to do in the end.
pub(super) fn ending(install: &Install, name: &str, more: &str) -> String {
    let text = game(install).read(&format!("assets/minecraft/shaders/core/{name}")).expect("program of the game");
    let mut text = String::from_utf8(text).expect("text");
    let end = text.rfind('}').expect("end of the program");
    text.insert_str(end, more);
    text
}

/// A pack that moves what has a given colour, as those that rework the interface do: what has it goes, the rest and the
/// text stay.
#[test]
fn a_pack_moves_what_has_its_colour() {
    let Some(install) = installed() else { return };
    let [plain, textured] = ["gui.vsh", "position_tex_color.vsh"].map(|name| moving(&install, name));
    let files = [("gui.vsh", plain.as_str()), ("position_tex_color.vsh", &textured)];
    let shaders = accepted_pack(&install, &pack("moving", &files));
    for card in cards() {
        let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
        let gui = &mut screen.gui;
        gui.scale_option = 2;
        gui.begin(W, H);
        gui.fill(10.0, 10.0, 30.0, 30.0, 0xff0a_141e);
        gui.fill(50.0, 10.0, 70.0, 30.0, 0xff0a_141f);
        gui.sprite("hud/hotbar", 10.0, 50.0, 182.0, 22.0, 0xff0a_141e);
        gui.text(&card.2, &crate::gui::plain("MMMM"), 10.0, 100.0, 0xff0a_141e, false, 0);
        let (image, _) = screen.draw();
        assert_eq!(texel(&image, 40, 40), BEHIND, "{:?}: the first one left", card.0);
        assert_eq!(texel(&image, 840, 40), [10, 20, 30, 255], "for half a window further");
        assert_eq!(texel(&image, 120, 40), [10, 20, 31, 255], "another colour stays");
        let any = |x: std::ops::Range<u32>, rows: std::ops::Range<u32>| {
            rows.flat_map(|y| x.clone().map(move |x| (x, y))).any(|(x, y)| texel(&image, x, y) != BEHIND)
        };
        assert!(!any(20..384, 100..144) && any(820..1184, 100..144), "{:?}: sprite", card.0);
        assert!(any(20..80, 200..220) && !any(820..880, 200..220), "{:?}: text", card.0);
    }
}

/// What the camera shows over the world, with its images, colours and blends, in its place under the rest of the screen.
#[test]
fn overlays_are_drawn_like_ours_in_their_place() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "overlays"));
    for card in cards() {
        let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
        let (device, queue) = (&card.1, &card.2);
        // Of the blocks: not read here.
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let sheet = sheet.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let (assets, models) = (Arc::new(game(&install)), crate::crack::tests::test_models());
        let mut ours = Overlays::new(device, queue, FORMAT, (&sheet, &sheet), assets, models, Default::default());
        let lists = [
            vec![
                GuiOverlay::Texture("misc/powder_snow_outline", 1.0),
                GuiOverlay::Texture("minecraft:misc/powder_snow_outline", 0.4),
            ],
            vec![GuiOverlay::Nausea(0.4)],
            vec![GuiOverlay::Scope(1.0)],
            vec![GuiOverlay::Scope(0.6)],
        ];
        for (i, list) in lists.into_iter().enumerate() {
            let gui = &mut screen.gui;
            gui.scale_option = 2;
            gui.begin(W, H);
            let scale = gui.scale;
            gui.overlays_here();
            gui.game_overlays(queue, 0, &list);
            let (found, _) = screen.draw();
            assert!(!screen.gui.recorded_faces().is_empty());
            let frame = crate::overlays::Frame { hud_fov: 70.0, block: None, water: None, fire: false, gui: list };
            ours.prepare(queue, &mut screen.up, &frame, (W, H), scale, Some);
            let expected = picture(device, queue, &mut screen.up, |pass| ours.draw_gui(pass));
            // Its colours are rounded down, ours are not rounded.
            assert_near(&format!("{:?}, list {i}", card.0), &found, &expected, 2, |_, _| true);
        }

        let mut order = |marked: bool, blurred: bool| {
            screen.names(|gui| {
                gui.vignette_rgb([0.1; 3]);
                if marked {
                    gui.overlays_here();
                }
                gui.fill(0.0, 0.0, 1.0, 1.0, 0xff00_0000);
                if blurred {
                    gui.blur(3);
                }
                gui.game_overlays(queue, 0, &[GuiOverlay::Nausea(0.5), GuiOverlay::Portal(0.5)]);
            })
        };
        assert_eq!(order(true, false), ["gui_vignette", "gui_nausea_overlay", "gui_textured", "gui_default"]);
        assert_eq!(order(true, true), ["gui_vignette", "gui_nausea_overlay", "gui_textured", "gui_default"]);
        assert_eq!(order(false, false), ["gui_vignette", "gui_default"], "a screen alone");
        assert_eq!(order(false, true), ["gui_vignette", "gui_default"], "a screen alone, blurred");
    }
}

/// A pack whose portal to the Nether is `images` images of a colour each, one above the other, with this animation.
fn portal_pack(test: &str, images: u8, animation: &str) -> std::path::PathBuf {
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-portal-pack-{test}")));
    let file = "assets/minecraft/textures/block/nether_portal.png";
    write(&pack, &[(&format!("{file}.mcmeta"), &format!("{{\"animation\":{animation}}}"))]);
    let color = |i: u8| [250 - 6 * i, 5 * i, if i.is_multiple_of(2) { 30 } else { 220 }, 255 - 3 * i];
    let texels: Vec<u8> = (0..images).flat_map(|i| [color(i); 256]).flatten().collect();
    let out = std::fs::File::create(pack.join(file)).expect("image");
    let mut encoder = png::Encoder::new(out, 16, 16 * u32::from(images));
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("header").write_image_data(&texels).expect("texels");
    pack
}

/// The veil seen from inside a portal to the Nether shows the image that the blocks show: the order, the durations and the
/// fades of its file, all its images. The background of a loading through a portal too, with the packs' shaders or ours.
/// Both showed one image after the other, a tick each, 32 at most.
#[test]
fn the_veil_of_the_portal_follows_its_file() {
    let Some(install) = installed() else { return };
    let Some(card) = cards().into_iter().next() else { return };
    let (device, queue) = (&card.1, &card.2);
    let shaders = accepted_pack(&install, &witness_pack(&install, "veil"));
    let files = [
        ("order", 2, r#"{"frametime":3,"frames":[1,0]}"#),
        ("fade", 3, r#"{"frametime":2,"interpolate":true,"frames":[2,{"index":0,"time":5},1]}"#),
        ("many", 40, r#"{"frametime":2}"#),
    ];
    for (name, images, animation) in files {
        let pack = portal_pack(name, images, animation);
        let mut screen = Screen::new(&card, over(&install, &pack), &shaders, DRAWN);
        // What the world shows: the layers of the blocks and their clock.
        let block = rc_assets::texture::load_animated(&screen.env.assets, "minecraft:block/nether_portal");
        let block = block.expect("portal");
        let steps = block.animation.expect("animated");
        let animation = rc_assets::TextureAnimation { texture: 0, steps: steps.frames, interpolate: steps.interpolate };
        let mut clock = rc_assets::AnimationClock::default();
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = sheet.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let (assets, models) = (Arc::new(game(&install)), crate::crack::tests::test_models());
        let mut ours = Overlays::new(device, queue, FORMAT, (&view, &view), assets, models, Default::default());
        let mut seen = BTreeSet::new();
        for ticks in 0..90 {
            let (now, next, share) = clock.frame(&animation);
            clock.tick(&animation);
            if ticks > 12 && ticks < 60 {
                continue;
            }
            let [now, next] = [now, next].map(|i| <[u8; 4]>::try_from(&block.frames[i as usize].rgba[..4]).unwrap());
            let mix = |c: usize| {
                let (a, b) = (f32::from(now[c]), f32::from(next[c]));
                (a + (b - a) * share as f32 / 1000.0).round() as u8
            };
            let shown = std::array::from_fn::<u8, 4, _>(mix);
            seen.insert(shown);
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64), rows_per_image: None };
            queue.write_texture(sheet.as_image_copy(), [shown; 256].as_flattened(), layout, sheet.size());

            let gui = &mut screen.gui;
            gui.scale_option = 2;
            gui.begin(W, H);
            gui.overlays_here();
            gui.game_overlays(queue, ticks, &[GuiOverlay::Portal(0.8)]);
            let scale = gui.scale;
            let (found, _) = screen.draw();
            let gui = vec![GuiOverlay::Portal(0.8)];
            let frame = crate::overlays::Frame { hud_fov: 70.0, block: None, water: None, fire: false, gui };
            ours.prepare(queue, &mut screen.up, &frame, (W, H), scale, |_| Some(0));
            let expected = picture(device, queue, &mut screen.up, |pass| ours.draw_gui(pass));
            assert_near(&format!("{name}, tick {ticks}"), &found, &expected, 2, |_, _| true);
        }
        assert!(seen.len() > 1);

        // The clock of the textures stays at its start in the tests: the first step, whatever the time of the screen.
        let first = &block.frames[animation.steps[0].0 as usize].rgba[..4];
        let mut front = Front::new(Vec::new(), "x".into());
        front.respawn_loading(LoadReason::NetherPortal);
        let mut plain = our_gui(&screen.env);
        for gui in [&mut screen.gui, &mut plain] {
            gui.scale_option = 2;
            gui.begin(W, H);
            front.draw(gui, queue, &Options::default(), None, 0.07);
        }
        let theirs = screen.draw().0;
        let ours = draw_ours(&screen.env, &mut plain, &mut screen.up);
        for (what, image) in [("packs", theirs), ("ours", ours)] {
            assert_eq!(texel(&image, 3, 3), first, "{name}: loading, {what}");
        }
    }
}

/// The loading of a world and a new configuration start the interface again, without what is over the world. What the camera
/// shows was drawn over them: by the shaders of packs without a blur, by ours through a portal.
#[test]
fn the_camera_shows_nothing_over_a_screen_alone() {
    let Some(install) = installed() else { return };
    let Some(card) = cards().into_iter().next() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "alone"));
    let mut theirs = Screen::new(&card, game(&install), &shaders, DRAWN);
    let mut ours = our_gui(&theirs.env);
    let mut options = Options::default();
    let reasons = [Some(LoadReason::NetherPortal), Some(LoadReason::EndPortal), Some(LoadReason::Other), None];
    for (blur, reason) in [0, 5].into_iter().flat_map(|blur| reasons.map(|reason| (blur, reason))) {
        options.set("menuBackgroundBlurriness", Val::I(blur));
        let what = format!("blur {blur}, {reason:?}");
        let mut front = Front::new(Vec::new(), "x".into());
        match reason {
            Some(reason) => front.respawn_loading(reason),
            None => front.open_reconfig(),
        }
        let mut alone = |gui: &mut Gui| {
            gui.scale_option = 2;
            gui.begin(W, H);
            gui.overlays_here();
            gui.begin(W, H);
            front.draw(gui, &card.2, &options, None, 0.0);
        };
        alone(&mut theirs.gui);
        theirs.gui.game_overlays(&card.2, 0, &[GuiOverlay::Nausea(0.5)]);
        let (_, [overlays, _]) = theirs.draw();
        let faces = theirs.gui.recorded_faces();
        assert!(faces.iter().all(|face| face.0 != "gui_nausea_overlay"), "{what}: recorded");
        assert_eq!(overlays, 0, "{what}: with a pack");

        alone(&mut ours);
        ours.upload(&card.1, &card.2, &mut theirs.up);
        let mut overlays = 0;
        picture(&card.1, &card.2, &mut theirs.up, |pass| {
            for after in [false, true] {
                ours.draw_among_faces(pass, after, None, |_| overlays += 1, |_| {});
            }
        });
        assert_eq!(overlays, 0, "{what}: without a pack");
    }
    // A dialog received during the configuration leaves the place of the overlays marked, over the panorama. Read in the source.
    let frame = include_str!("../app_frame.rs");
    assert!(frame.contains("hud_hidden: self.hud.hidden || self.front.shows_panorama(),"));
}

/// The cube of the title screen, whichever way it is turned, and its veil, the first thing of the interface.
#[test]
fn the_panorama_is_drawn_like_ours() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "panorama"));
    let assets = PanoramaAssets::load(&game(&install)).expect("panorama");
    for card in cards() {
        let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
        let (device, queue) = (&card.1, &card.2);
        let mut panorama = Panorama::new(device, queue, FORMAT, &assets);
        for spin in [0.0, 47.0, 200.0] {
            panorama.spin = spin;
            panorama.prepare(queue, &mut screen.up, (W, H));
            let expected = picture(device, queue, &mut screen.up, |pass| {
                panorama.draw_cube(pass);
                panorama.draw_veil(pass);
            });
            let names = screen.names(|gui| {
                gui.fill(0.0, 0.0, 10.0, 10.0, 0);
                gui.game_panorama_veil();
            });
            assert_eq!(names, ["gui_textured", "gui_default"]);
            let Screen { gui, packs, up, .. } = &mut screen;
            let values = FrameValues { size: (W, H), ..Default::default() };
            packs.begin(&values, None);
            panorama.record(packs, (W, H));
            gui.record_game_faces(packs, &values);
            packs.draws.upload(queue, up);
            let found = picture(device, queue, up, |pass| {
                packs.draws.replay(Family::Panorama, Layer::Front, pass);
                gui.draw_among_faces(pass, false, Some(&packs.draws), |_| {}, |_| {});
            });
            assert_near(&format!("{:?}, turned by {spin}", card.0), &found, &expected, 2, |_, _| true);
        }
    }
}

/// The sky of the End behind the loading screen, at a scale at which the window is not a whole number of units: with the
/// shapes of the interface, and alone. Ours had its images upside down, and was stretched to a whole number of units.
#[test]
fn the_sky_of_the_end_goes_to_the_portals() {
    let Some(install) = installed() else { return };
    let witness = witness_pack(&install, "end");
    let shaders = accepted_pack(&install, &witness);
    let program = "rendertype_end_portal.fsh";
    let text = over(&install, &witness).read(&format!("assets/minecraft/shaders/core/{program}")).expect("program");
    let text = String::from_utf8(text).expect("text");
    let alone = accepted_pack(&install, &pack("end", &[(program, &text)]));
    let families = [Family::Interface, Family::Portals];
    let sky = |gui: &mut Gui| {
        gui.scale_option = 3;
        gui.begin(W, H);
        gui.end_portal(0.0, 0.0, gui.width, gui.height);
        gui.fill(10.0, 10.0, 20.0, 20.0, 0xffff_ffff);
    };
    // Of its sixteen layers, some have texels that meet on the very center of a pixel: either is right.
    let check = |backend, found: &[u8], expected: &[u8]| {
        let far = far(found, expected, 3).len() as u32;
        assert!(far < W * H / 25, "{backend:?}: {far} pixels away");
    };
    // Of the first card, on Vulkan: the compiler of DX12 rounds the angles of our own layers otherwise.
    let mut expected = None;
    for card in cards() {
        let mut screen = Screen::new(&card, game(&install), &shaders, &families);
        let expected = expected.get_or_insert_with(|| {
            let mut ours = our_gui(&screen.env);
            sky(&mut ours);
            draw_ours(&screen.env, &mut ours, &mut screen.up)
        });
        sky(&mut screen.gui);
        let (found, _) = screen.draw();
        let names: Vec<&str> = screen.gui.recorded_faces().iter().map(|(name, ..)| *name).collect();
        assert_eq!(names, ["end_portal_gui", "gui_default"]);
        check(card.0, &found, expected);

        // Of the shapes, only the sky is the pack's: no atlas.
        let images = images(&screen.env.assets, &alone, &families).expect("images of the sky");
        assert_eq!((images.atlases.len(), images.alone.len()), (0, 2));
        let (packs, _) = PackShaders::new(&card.1, &alone, FORMAT, &families);
        let mut packs = packs.expect("portals");
        assert_eq!(packs.families.keys().collect::<Vec<_>>(), [&Family::Portals]);
        packs.load_atlases((&card.1, &card.2), &alone.replaced, images.atlases, images.settings);
        assert!(packs.atlases.is_none());
        screen.gui.give_to_packs(&card.2, &images.alone, None, [false, false, true, false]);
        assert!(!screen.gui.records_game_faces());
        screen.packs = packs;
        sky(&mut screen.gui);
        let (found, _) = screen.draw();
        assert_eq!(screen.gui.recorded_faces().len(), 1);
        check(card.0, &found, expected);
    }
}

/// The portals of the world, ours, show the first row of their images at the bottom of the screen, like the program of the
/// game above. They need no game: a sky of two rows, white and black, without any layer over it.
#[test]
fn the_portals_of_the_world_are_not_upside_down() {
    use crate::block_fx::{BlockFx, FxFrame, PortalVertex};
    for (backend, device, queue) in cards() {
        // Of the camera, the portals only read the first entry.
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let mut camera = [0.0f32; 64];
        camera[..16].copy_from_slice(&glam::Mat4::IDENTITY.to_cols_array());
        let camera = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&camera),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let camera = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() }],
        });
        let mut fx = BlockFx::new(&device, &camera_layout, FORMAT);
        let sky = Image { width: 1, height: 2, rgba: [WHITE, [0, 0, 0, 255]].concat() };
        fx.set_textures(&device, &queue, [&sky; 4]);
        let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let portals = corners.map(|[x, y]| PortalVertex { pos: [x, y, 0.5], layers: 0 }).to_vec();
        let mut up = Uploader::new(&device, true);
        fx.upload(&queue, &mut up, &FxFrame { portals, ..Default::default() });
        let found = picture(&device, &queue, &mut up, |pass| {
            pass.set_bind_group(0, &camera, &[]);
            fx.draw_portals(pass);
        });
        let (top, bottom) = (texel(&found, W / 2, H / 4), texel(&found, W / 2, H * 3 / 4));
        assert_eq!(top, [0, 0, 0, 255], "{backend:?}");
        assert!(bottom[..3].iter().all(|c| *c > 0), "{backend:?}: {bottom:?}");
    }
}

/// How many atlases and images of the interface the card holds for the packs; `None`: it does not say.
fn held(device: &wgpu::Device) -> Option<[usize; 2]> {
    let report = device.generate_allocator_report()?;
    let named = |name: &str| report.allocations.iter().filter(|a| a.name.starts_with(name)).count();
    Some(["atlas for the shaders of packs", "image of the interface for the shaders of packs"].map(named))
}

/// Without a family that reads one, no atlas is read nor made; the interface has its three, once each, and nothing is
/// left of them once it is ours again. A pack that touches none of this leaves the interface as it is.
#[test]
fn atlases_only_exist_for_the_families_that_read_them() {
    let Some(install) = installed() else { return };
    let vanilla = game(&install);
    let with = |test: &str, name: &str| {
        let text = vanilla.read(&format!("assets/minecraft/shaders/core/{name}")).expect("program of the game");
        let text = String::from_utf8(text).expect("text") + "\n// mine\n";
        accepted_pack(&install, &pack(test, &[(name, &text)]))
    };
    let (interface, panorama, light) =
        (with("atlas-gui", "gui.fsh"), with("atlas-panorama", "panorama.fsh"), with("atlas-light", "lightmap.fsh"));
    let ids = |shaders: &PackShaderSources, drawn: &[Family]| {
        images(&vanilla, shaders, drawn).map(|images| images.atlases.into_keys().collect::<Vec<_>>())
    };
    let all = ["minecraft:banner_patterns", "minecraft:gui", "minecraft:map_decorations"];
    assert_eq!(ids(&interface, DRAWN).as_deref(), Some(all.as_slice()));
    assert_eq!(ids(&interface, &[Family::Panorama]), None);
    assert_eq!((ids(&panorama, DRAWN), ids(&light, DRAWN)), (None, None));
    let unjudged = PackShaderSources { unjudged: Some(Unjudged::NoCompiler), ..(*interface).clone() };
    assert_eq!(ids(&unjudged, DRAWN), None);
    // Too large for the atlas: the game fails to load.
    let (settings, ours) = (atlas::settings(&Default::default(), 64), GuiAtlas::load(&vanilla));
    assert!(PackImages::load(&vanilla, &interface, DRAWN, settings, (&ours, &[])).is_err());

    for card in cards() {
        let (backend, device, queue) = &card;
        let settle = || {
            queue.submit([]);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("sent");
        };
        let mut packs = PackShaders::new(device, &panorama, FORMAT, DRAWN).0.expect("panorama");
        let left_out =
            packs.load_atlases((device, queue), &panorama.replaced, Default::default(), Default::default());
        assert_eq!(packs.families.keys().collect::<Vec<_>>(), [&Family::Panorama]);
        assert!(packs.atlases.is_none() && left_out.is_empty(), "{backend:?}");
        assert_eq!(held(device).unwrap_or_default(), [0, 0], "{backend:?}");

        let mut screen = Screen::new(&card, game(&install), &interface, DRAWN);
        settle();
        if let Some([atlases, alone]) = held(device) {
            eprintln!("{backend:?}: {atlases} atlases, {alone} images");
            assert_eq!(atlases, 3);
            assert!(alone > 50);
        }
        scene(&mut screen.gui, queue, 2, 0);
        assert!(screen.gui.records_game_faces());
        screen.draw();
        // What the renderer does at a load without packs.
        screen.gui.give_to_packs(queue, &[], None, [false; 4]);
        screen.packs = packs;
        settle();
        assert_eq!(held(device).unwrap_or_default(), [0, 0], "{backend:?}");
        assert!(!screen.gui.records_game_faces());
        scene(&mut screen.gui, queue, 2, 0);
        let found = draw_ours(&screen.env, &mut screen.gui, &mut screen.up);
        assert!(screen.gui.recorded_faces().is_empty());
        let mut ours = our_gui(&screen.env);
        // As many frames as the other, for the text whose letters change.
        for _ in 0..2 {
            scene(&mut ours, queue, 2, 0);
        }
        assert!(found == draw_ours(&screen.env, &mut ours, &mut screen.up), "{backend:?}: not as before");
    }

    // A card that cannot hold them: the interface stays ours, and the player is told.
    let limits = wgpu::Limits { max_texture_dimension_2d: 256, ..Default::default() };
    for (backend, device, queue) in cards_within(limits) {
        let mut packs = PackShaders::new(&device, &interface, FORMAT, DRAWN).0.expect("families");
        let read = images(&vanilla, &interface, DRAWN).expect("images");
        let left_out = packs.load_atlases((&device, &queue), &interface.replaced, read.atlases, read.settings);
        assert!(packs.atlases.is_none() && packs.families.is_empty(), "{backend:?}");
        assert_eq!(left_out, BTreeSet::from(["minecraft:core/gui".to_owned()]));
    }
}

/// The images that change with time do it on the atlases too, those made again for other choices of the player included;
/// an image written while playing (icon of a server, face of a player) is seen as soon as it is.
#[test]
fn moving_images_and_written_ones_are_followed() {
    let Some(install) = installed() else { return };
    let root = witness_pack(&install, "moving-images");
    let slot = "assets/minecraft/textures/gui/sprites/container/slot.png";
    write(&root, &[(&format!("{slot}.mcmeta"), r#"{"animation": {"frametime": 1}}"#)]);
    let mut encoder = png::Encoder::new(std::fs::File::create(root.join(slot)).expect("file"), 18, 36);
    encoder.set_color(png::ColorType::Rgba);
    let texels = [[RED; 18 * 18], [GREEN; 18 * 18]].concat();
    encoder.write_header().expect("header").write_image_data(texels.as_flattened()).expect("texels");
    let shaders = accepted_pack(&install, &root);
    for card in cards() {
        let mut screen = Screen::new(&card, over(&install, &root), &shaders, DRAWN);
        let seen = |screen: &mut Screen, tick: bool, icon: Option<[u8; 4]>| {
            if tick {
                screen.packs.tick(&card.1, &card.2);
            }
            if let Some(color) = icon {
                assert!(screen.gui.write_sprite(&card.2, "dyn/face/0", (8, 8), [color; 64].as_flattened()));
            }
            screen.gui.scale_option = 1;
            screen.gui.begin(W, H);
            screen.gui.sprite("container/slot", 0.0, 0.0, 18.0, 18.0, 0xffff_ffff);
            screen.gui.sprite("dyn/face/0", 20.0, 0.0, 8.0, 8.0, 0xffff_ffff);
            let (image, _) = screen.draw();
            (texel(&image, 9, 9), texel(&image, 24, 4))
        };
        assert_eq!(seen(&mut screen, false, None), (RED, BEHIND), "{:?}: nothing written yet", card.0);
        assert_eq!(seen(&mut screen, true, Some(WHITE)), (GREEN, WHITE));
        assert_eq!(seen(&mut screen, false, None), (GREEN, WHITE), "the clock did not move");
        assert_eq!(seen(&mut screen, true, Some(RED)), (RED, RED));

        let mut options = Options::default();
        options.set("mipmapLevels", Val::I(0));
        let atlases = screen.packs.atlases.as_mut().expect("atlases");
        let made = atlases.names().len();
        let again = atlases.follow((&card.1, &card.2), &screen.env.assets, atlas::settings(&options, 16384));
        assert_eq!(again, Ok(true));
        screen.gui.follow_atlases(atlases);
        assert_eq!(seen(&mut screen, false, None), (RED, RED));
        assert_eq!(seen(&mut screen, true, None), (GREEN, RED), "{:?}: the old atlas", card.0);
        crate::render::wait_for_released_gpu_memory(&card.1);
        if let Some([atlases, _]) = held(&card.1) {
            assert_eq!(atlases, made, "{:?}: the old ones are kept", card.0);
        }
    }
}

/// The channels that a pack puts in the place of each other.
fn turned([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    [g, b, r, a]
}

const TURNED: &str = "fragColor = fragColor.gbra;\n";

/// The models of the screens are seen through an image: cut at the edges of their place whoever draws them, under what
/// comes next, and in the colours that the packs give to that image.
#[test]
fn models_are_seen_through_an_image() {
    let Some(install) = installed() else { return };
    let witness = accepted_pack(&install, &witness_pack(&install, "models"));
    let changed = ending(&install, "position_tex_color.fsh", TURNED);
    let changed = accepted_pack(&install, &pack("models", &[("position_tex_color.fsh", &changed)]));
    let place = [30.0, 40.0, 79.0, 110.0];
    for card in cards() {
        let sheet = Sheet::new(&card.1);
        let mut theirs = Screen::new(&card, game(&install), &witness, DRAWN);
        let mut ours = our_gui(&theirs.env);
        for scale in 1..=6 {
            let draw = |gui: &mut Gui| {
                gui.scale_option = scale;
                gui.begin(W, H);
                gui.fill(20.0, 30.0, 60.0, 120.0, 0xff00_ff00);
                gui.models_in(place);
                gui.fill(25.0, 35.0, 40.0, 50.0, 0xffff_0000);
            };
            let what = format!("{:?}, scale {scale}", card.0);
            draw(&mut theirs.gui);
            let (found, calls) = theirs.draw_with(Some(&sheet));
            assert_eq!(calls, [0, 1], "{what}: the models are drawn once");
            assert_eq!(theirs.gui.size_of_models(&card.1).map(|size| size.1), Some(70 * theirs.gui.scale));
            let faces = theirs.gui.recorded_faces();
            assert_eq!(
                faces.iter().map(|face| face.0).collect::<Vec<_>>(),
                ["gui_default", "gui_textured_premultiplied_alpha", "gui_default"]
            );
            assert_eq!(corners(&faces[1].2), around([30.0, 40.0, 49.0, 70.0]));
            assert!(faces[1].2.iter().all(|vertex| vertex.color == WHITE));
            draw(&mut ours);
            let expected = draw_ours_with(&theirs.env, &mut ours, &mut theirs.up, Some(&sheet));
            assert_near(&what, &found, &expected, 2, |_, _| true);

            let k = ours.scale;
            let [left, top, right, bottom] = place.map(|v| v as u32 * k);
            for (x, y) in [(left - 1, bottom - 1), (right - 1, top - 1), (right, bottom - 1), (right - 1, bottom)] {
                let behind = if x < 60 * k && y < 120 * k && y >= 30 * k { GREEN } else { BEHIND };
                assert_eq!(texel(&expected, x, y), behind, "{what}: nothing goes past the edge, {x} {y}");
            }
            let at = |v: u32, size: u32| (f64::from(v) + 0.5) / f64::from(size) * 255.0;
            for (x, y) in [(right - 1, top), (right - 1, bottom - 1), (left + 45 * k, top + 30 * k)] {
                let [r, g, ..] = texel(&found, x, y).map(f64::from);
                let wanted = [at(x, W), 255.0 - at(y, H)].map(|c| c * 0.5);
                let behind = [BEHIND[0], BEHIND[1]].map(|c| f64::from(c) * 0.5);
                assert!((r - wanted[0] - behind[0]).abs() < 2.0, "{what}: {r} at {x} {y}");
                assert!((g - wanted[1] - behind[1]).abs() < 2.0, "{what}: {g} at {x} {y}");
            }
            assert_eq!(texel(&found, 32 * k, 42 * k), RED, "{what}: what comes next is over them");
        }

        // Nothing behind, to see the colours of the image alone.
        let mut theirs = Screen::new(&card, game(&install), &changed, DRAWN);
        let draw = |gui: &mut Gui| {
            gui.scale_option = 2;
            gui.begin(W, H);
            gui.fill(0.0, 0.0, 200.0, 200.0, 0xff00_0000);
            gui.models_in(place);
        };
        draw(&mut ours);
        let expected = draw_ours_with(&theirs.env, &mut ours, &mut theirs.up, Some(&sheet));
        draw(&mut theirs.gui);
        let (found, _) = theirs.draw_with(Some(&sheet));
        let there = turned(texel(&expected, 100, 200));
        assert!(there[1] < 3 && there[2] > 5, "{there:?}");
        assert!(texel(&found, 100, 200).iter().zip(there).all(|(a, b)| a.abs_diff(b) <= 1), "{:?}: colours", card.0);
    }
}

/// Every screen that shows a model gives the place of its image.
#[test]
fn every_model_of_a_screen_has_its_place() {
    use crate::special::{ModelReq, request_model};
    let Some(install) = installed() else { return };
    let Some(card) = cards().into_iter().next() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "requests"));
    let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
    let rect = [30.0, 40.0, 79.0, 110.0];
    let requests = [
        ModelReq::Entity { id: 1, rect, size: 30.0, offset: 0.0, mouse: (0.0, 0.0) },
        ModelReq::Book { rect, open: 1.0, flip: [0.0; 2] },
        ModelReq::Stand { rect, equipment: Vec::new() },
    ];
    for request in requests {
        let faces = screen.faces(|gui| request_model(gui, request));
        assert_eq!(faces.len(), 1);
        assert_eq!(
            (faces[0].0, corners(&faces[0].2)),
            ("gui_textured_premultiplied_alpha", around([30.0, 40.0, 49.0, 70.0]))
        );
    }
}

/// The pie chart of the profiler and the banner of the loom are drawn aside too: what they show does not change, at any
/// scale of the interface, and the packs see one image.
#[test]
fn the_pie_chart_and_the_banner_are_images_too() {
    use crate::debug_charts::{draw_pie_disc, pie_slices};
    use crate::gui::aside::Aside;
    use crate::profiler::Field;
    let Some(install) = installed() else { return };
    let share = |(i, percentage): (usize, f64)| Field { name: format!("part {i}"), percentage, global: 0.0, count: 1 };
    let fields: Vec<Field> = [41.0, 3.5, 25.5, 17.0, 13.0].into_iter().enumerate().map(share).collect();
    let chart = |gui: &mut Gui| {
        gui.draw_pie_aside([20.0, 100.0, 280.0, 214.0], pie_slices(&fields), |gui, slices| {
            draw_pie_disc(gui, slices, 150.0, 100.0, 214.0);
        });
    };
    let flag = |gui: &mut Gui| {
        gui.draw_aside(Aside::Banner, [300.0, 20.0, 320.0, 60.0], |gui| {
            let part = [1.0, 1.0, 20.0, 40.0];
            gui.sprite_stretch("banner/base", (64.0, 64.0), part, [300.0, 20.0, 20.0, 40.0], 0xffb0_2e26);
            gui.sprite_stretch("banner/creeper", (64.0, 64.0), part, [300.0, 20.0, 20.0, 40.0], 0xfff9_fffe);
        });
    };
    let draw = |gui: &mut Gui, scale: u32| {
        gui.scale_option = scale;
        gui.begin(W, H);
        gui.fill(10.0, 90.0, 290.0, 220.0, 0x9050_5050);
        chart(gui);
        gui.fill(140.0, 150.0, 160.0, 170.0, 0xff00_ff00);
        flag(gui);
    };
    let witness = accepted_pack(&install, &witness_pack(&install, "charts"));
    let slices = game(&install).read("assets/minecraft/shaders/core/position_color.fsh").expect("program of the game");
    let slices = String::from_utf8(slices).expect("text").replace("color = vertexColor;", "color = vertexColor.gbra;");
    let gui = ending(&install, "gui.vsh", "// changed\n");
    let changed = pack("charts", &[("position_color.fsh", &slices), ("gui.vsh", &gui)]);
    let changed = accepted_pack(&install, &changed);
    let with_debug = [Family::Interface, Family::Debug];
    for card in cards() {
        for (shaders, drawn, turns) in
            [(&witness, DRAWN, false), (&witness, &with_debug[..], false), (&changed, &with_debug[..], true)]
        {
            let mut theirs = Screen::new(&card, game(&install), shaders, drawn);
            let mut ours = our_gui(&theirs.env);
            for scale in 1..=3 {
                let what = format!("{:?}, {drawn:?}, scale {scale}", card.0);
                draw(&mut ours, scale);
                let mut expected = draw_ours(&theirs.env, &mut ours, &mut theirs.up);
                draw(&mut theirs.gui, scale);
                let (found, _) = theirs.draw();
                let names: Vec<_> = theirs.gui.recorded_faces().iter().map(|face| face.0).collect();
                let image = "gui_textured_premultiplied_alpha";
                assert_eq!(names, ["gui_default", image, "gui_default", image], "{what}");
                let k = ours.scale;
                let over = |x: u32, y: u32| (140 * k..160 * k).contains(&x) && (150 * k..170 * k).contains(&y);
                assert_eq!(texel(&found, 150 * k, 160 * k), GREEN, "{what}: what comes next is over the chart");
                let chart = |x: u32, y: u32| (20 * k..280 * k).contains(&x) && (100 * k..214 * k).contains(&y);
                // Of the slices alone: the rest of the image is empty, the background shows.
                let background = texel(&expected, 21 * k, 101 * k);
                if turns {
                    let texels = expected.as_chunks_mut().0.iter_mut().enumerate();
                    for (i, texel) in texels {
                        let (x, y) = (i as u32 % W, i as u32 / W);
                        if chart(x, y) && !over(x, y) && *texel != background {
                            *texel = turned(*texel);
                        }
                    }
                }
                // Along a side of a slice, a pixel is of one or of the other.
                let far = far(&found, &expected, 2);
                assert!(far.iter().all(|&(x, y)| chart(x, y)), "{what}: outside the chart");
                assert!(far.len() < 40, "{what}: {} pixels", far.len());
                let slices = found.as_chunks::<4>().0.iter().enumerate();
                let slices = slices.filter(|(i, texel)| {
                    chart(*i as u32 % W, *i as u32 / W) && **texel != background && **texel != GREEN
                });
                assert!(slices.count() as u32 > 15000 * k * k, "{what}: no chart");
            }
        }

        // Smaller on the screen than its image, whose size does not follow.
        let mut theirs = Screen::new(&card, game(&install), &witness, DRAWN);
        theirs.gui.scale_option = 2;
        theirs.gui.begin(W, H);
        theirs.gui.pose = 0.5;
        chart(&mut theirs.gui);
        let (found, _) = theirs.draw();
        assert_eq!(corners(&theirs.gui.recorded_faces()[0].2), around([10.0, 50.0, 130.0, 57.0]));
        assert_eq!(theirs.gui.size_of(Aside::PieChart), Some((520, 228)));
        assert_ne!(texel(&found, 150, 156), BEHIND, "{:?}: slices under the centre", card.0);
        assert_eq!(texel(&found, 24, 104), BEHIND, "{:?}: a corner", card.0);
    }
}
