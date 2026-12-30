//! Depth that the effects of the packs read, outlines of the glowing entities and blur of the menus drawn from their
//! files, and full-screen copies drawn with their programs, on a real card.

use glam::Mat4;
use rc_data::Install;
use wgpu::util::{DeviceExt, TextureBlitter};

use super::copies::FullScreen;
use super::post_chain::{DepthsRead, Drawn, GameImages, Moments, PackEffects, Refusal};
use super::tests::{installed, over, witness_pack};
use super::tests_ecarts_sh07::{FORMAT, Files, VALUES, effect, effects_of, fragment, pack, pass, texel};
use super::uniforms::{FrameValues, time_for_effects};
use crate::blur::tests::{TestFrame, difference, test_image};
use crate::blur::{Blur, work_texture};
use crate::debug_render::{DebugLines, Layer};
use crate::entity_outline::{EntityOutline, TARGET_FORMAT};
use crate::oit::{CopiesOfPacks, Oit};
use crate::post_fx::Effect;
use crate::render::upload::Uploader;

const MAIN: &str = "minecraft:main";
const OUTLINE: &str = "minecraft:entity_outline";
const OUTLINE_FILE: &str = "assets/minecraft/post_effect/entity_outline.json";
const BLUR_FILE: &str = "assets/minecraft/post_effect/blur.json";
const SIZE: (u32, u32) = (64, 48);
const NEAR: f32 = 0.05;
const FAR: f32 = 512.0;
/// x, y, width, height, from the top left corner.
type Area = [u32; 4];

/// Full-screen triangle at the depth of the viewport, and the texels of an image as they are.
const SHADER: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(image, vec2<i32>(at.xy), 0);
}";

/// Depth in the frame of what is this far from the eye, in blocks.
fn depth_at(distance: f32) -> f32 {
    let projection = crate::render::perspective(70.0, SIZE.0 as f32 / SIZE.1 as f32, NEAR, FAR);
    let at = projection * glam::Vec4::new(0.0, 0.0, -distance, 1.0);
    at.z / at.w
}

fn byte(depth: f32) -> i16 {
    (depth * 255.0).round() as i16
}

struct Rig {
    device: wgpu::Device,
    queue: wgpu::Queue,
    up: Uploader,
    blur: Blur,
}

impl Rig {
    fn new() -> Option<Rig> {
        let (device, queue) = crate::render::upload::tests::gpu()?;
        Some(Rig { up: Uploader::new(&device, true), blur: Blur::new(&device, FORMAT), device, queue })
    }

    /// Copies an image into a target of this format, or writes the depth of the viewport without one.
    fn pipeline(&self, target: Option<wgpu::TextureFormat>) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
        let source = wgpu::ShaderSource::Wgsl(SHADER.into());
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source });
        let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let read = [Some(&layout)];
        let bind_group_layouts = if target.is_some() { read.as_slice() } else { &[] };
        let desc = wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts, ..Default::default() };
        let targets = [target.map(wgpu::ColorTargetState::from)];
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&self.device.create_pipeline_layout(&desc)),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: target.map(|_| wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            primitive: Default::default(),
            depth_stencil: target.is_none().then(|| crate::entity_outline::depth_ignored(true)),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        (pipeline, layout)
    }

    /// Depth target of the frame holding these depths, and nothing elsewhere.
    fn depth(&self, areas: &[(Area, f32)]) -> wgpu::TextureView {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = work_texture(&self.device, "depth", SIZE, wgpu::TextureFormat::Depth32Float, usage);
        let view = texture.create_view(&Default::default());
        let (pipeline, _) = self.pipeline(None);
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(depth_attachment(&view, wgpu::LoadOp::Clear(0.0))),
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            for ([x, y, w, h], depth) in areas {
                pass.set_viewport(*x as f32, *y as f32, *w as f32, *h as f32, *depth, *depth);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue.submit([enc.finish()]);
        view
    }

    /// What a depth target holds, row after row from the top.
    fn depths(&self, depth: &wgpu::TextureView) -> Vec<f32> {
        let frame = TestFrame::new(&self.device, SIZE, wgpu::TextureFormat::R32Float);
        let (pipeline, layout) = self.pipeline(Some(wgpu::TextureFormat::R32Float));
        let entries = &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) }];
        let desc = wgpu::BindGroupDescriptor { label: None, layout: &layout, entries };
        let group = self.device.create_bind_group(&desc);
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = frame_pass(&mut enc, &frame.view, None);
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        frame.read(&self.device, &self.queue).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
    }

    fn prepare(&mut self, packs: &mut PackEffects, effects: &mut Vec<Effect>, moments: Moments) -> DepthsRead {
        let values = FrameValues { size: SIZE, ..VALUES };
        packs.prepare(&self.device, &self.queue, &mut self.up, FORMAT, &values, effects, moments)
    }

    /// Sends what [`Self::prepare`] wrote, for the copies drawn without an effect.
    fn send(&mut self) {
        self.up.submit(&self.queue, self.device.create_command_encoder(&Default::default()).finish());
    }

    /// The effect `id` over a black frame that has these depths.
    fn effect(&mut self, packs: &mut PackEffects, id: &str, images: GameImages<'_>) -> (DepthsRead, Vec<u8>) {
        let frame = TestFrame::new(&self.device, SIZE, FORMAT);
        frame.fill(&self.queue, &black());
        let number = packs.number(id).expect("effect of the pack");
        let mut list = vec![Effect::Pack(number)];
        let read = self.prepare(packs, &mut list, Moments::default());
        assert_eq!(list, [Effect::Pack(number)], "{id} is not drawn");
        let mut enc = self.device.create_command_encoder(&Default::default());
        let (device, queue, up) = (&self.device, &self.queue, &mut self.up);
        let values = FrameValues { size: SIZE, ..VALUES };
        packs.run(number, device, queue, up, &mut enc, (&frame.texture, &frame.view), &values, images, None);
        self.up.submit(queue, enc.finish());
        (read, frame.read(&self.device, &self.queue))
    }

    /// Outlines made from `silhouettes` and laid over `image`, in the order of `render/frame.rs`.
    fn outline(
        &mut self,
        mut packs: Option<&mut PackEffects>,
        (image, silhouettes): (&[u8], &[u8]),
        depth: Option<&wgpu::TextureView>,
    ) -> (Drawn, Vec<u8>) {
        let frame = TestFrame::new(&self.device, SIZE, FORMAT);
        frame.fill(&self.queue, image);
        let desc = image_of(TARGET_FORMAT);
        let given = self.device.create_texture_with_data(&self.queue, &desc, Default::default(), silhouettes);
        if let Some(packs) = &mut packs {
            let read = self.prepare(packs, &mut Vec::new(), Moments { outline: true, ..Default::default() });
            assert!(!read.hand, "the hand is not drawn yet");
        }
        let own_depth = self.depth(&[]);
        let mut own = EntityOutline::new(&self.device, FORMAT);
        own.ensure(&self.device, SIZE);
        let (target, outline) = own.targets().expect("made");
        let mut enc = self.device.create_command_encoder(&Default::default());
        let copy = TextureBlitter::new(&self.device, TARGET_FORMAT);
        copy.copy(&self.device, &mut enc, &given.create_view(&Default::default()), target);
        let (device, queue, up) = (&self.device, &self.queue, &mut self.up);
        let values = FrameValues { size: SIZE, ..VALUES };
        let images = GameImages { depth, hand_depth: None, outline: Some((target, outline)) };
        let drawn = packs.as_mut().map_or(Drawn::Ours, |packs| {
            packs.outline(device, queue, up, &mut enc, (&frame.texture, &frame.view), &values, images, None)
        });
        if drawn == Drawn::Ours {
            own.process(&mut enc, None);
        }
        own.show(drawn == Drawn::Nobody);
        {
            let mut pass = frame_pass(&mut enc, &frame.view, Some(&own_depth));
            let shown = own.shown().expect("made");
            if !packs.is_some_and(|packs| packs.copies.draw(FullScreen::Outline, device, &mut pass, shown)) {
                own.composite(&mut pass);
            }
        }
        self.up.submit(queue, enc.finish());
        (drawn, frame.read(&self.device, &self.queue))
    }

    /// A frame with a menu over `image`, blurred, or without one.
    fn menu(&mut self, mut packs: Option<&mut PackEffects>, image: &[u8], open: bool) -> (Drawn, Vec<u8>) {
        let frame = TestFrame::new(&self.device, SIZE, FORMAT);
        frame.fill(&self.queue, image);
        if let Some(packs) = &mut packs {
            let read = self.prepare(packs, &mut Vec::new(), Moments { menu: open, ..Default::default() });
            assert_eq!(read, DepthsRead::default(), "the depth is empty by then");
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        let (device, queue, up) = (&self.device, &self.queue, &mut self.up);
        let values = FrameValues { size: SIZE, ..VALUES };
        let mut drawn = Drawn::Nobody;
        if open {
            drawn = packs.map_or(Drawn::Ours, |packs| {
                packs.menu_blur(device, queue, up, &mut enc, (&frame.texture, &frame.view), &values, None)
            });
            if drawn == Drawn::Ours {
                self.blur.run(device, queue, up, &mut enc, &frame.texture, &frame.view, VALUES.menu_blur, None);
            }
        }
        self.up.submit(queue, enc.finish());
        (drawn, frame.read(&self.device, &self.queue))
    }
}

fn depth_attachment(view: &wgpu::TextureView, load: wgpu::LoadOp<f32>) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    let depth_ops = Some(wgpu::Operations { load, store: wgpu::StoreOp::Store });
    wgpu::RenderPassDepthStencilAttachment { view, depth_ops, stencil_ops: None }
}

fn frame_pass<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    depth: Option<&wgpu::TextureView>,
) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: depth.map(|view| depth_attachment(view, wgpu::LoadOp::Load)),
        ..Default::default()
    })
}

fn image_of(format: wgpu::TextureFormat) -> wgpu::TextureDescriptor<'static> {
    let drawn_and_read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
    wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | drawn_and_read,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }
}

fn black() -> Vec<u8> {
    [0, 0, 0, 255].repeat((SIZE.0 * SIZE.1) as usize)
}

/// Transparent, but for a red rectangle and a half transparent green one below it.
fn silhouettes() -> Vec<u8> {
    let texel = |i: u32| match (i % SIZE.0, i / SIZE.0) {
        (10..30, 5..20) => [255, 0, 0, 255],
        (20..50, 25..40) => [0, 200, 40, 128],
        _ => [0; 4],
    };
    (0..SIZE.0 * SIZE.1).flat_map(texel).collect()
}

fn effects_from(install: &Install, test: &str, files: Files<'_>) -> PackEffects {
    effects_of(over(install, &pack(&format!("sh08-{test}"), files)))
}

/// An effect reads the depth of the world, 1 at the near plane and 0 at the far one, with that of the hand laid over it,
/// farther or not, first row at the bottom; nothing at all once the depth is cleared. It was not drawn. The frame keeps
/// its depths only for it.
#[test]
fn an_effect_reads_the_depth_of_the_world_and_of_the_hand() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let show = fragment(
        "uniform sampler2D ASampler;",
        "gl_FragCoord.y < 1.0 ? vec4(textureSize(ASampler, 0) / 255.0, 0.0, 1.0) : vec4(texture(ASampler, at).rrr, 1.0)",
    );
    let blend = fragment("uniform sampler2D ASampler;", "vec4(texture(ASampler, vec2(0.5, at.y)).rrr, 1.0)");
    let red = fragment("", "vec4(1.0, 0.0, 0.0, 1.0)");
    let of_the_frame = ["A~minecraft:main"];
    let blended = pass("mine:blend", &of_the_frame, MAIN, "").replace("\"use_depth", "\"bilinear\":true,\"use_depth");
    let files = [
        ("assets/mine/shaders/show.fsh", show.as_str()),
        ("assets/mine/shaders/blend.fsh", &blend),
        ("assets/mine/shaders/red.fsh", &red),
        ("assets/mine/post_effect/show.json", &effect("", &[pass("mine:show", &of_the_frame, MAIN, "")])),
        ("assets/mine/post_effect/blend.json", &effect("", &[blended])),
        ("assets/mine/post_effect/red.json", &effect("", &[pass("mine:red", &[], MAIN, "")])),
    ];
    let mut packs = effects_from(&install, "depth", &files);

    let (near, close, far) = (depth_at(NEAR), depth_at(0.1), depth_at(FAR));
    assert!((near - 1.0).abs() < 1e-6 && far.abs() < 1e-6 && (close - 0.5).abs() < 1e-3, "{near} {close} {far}");
    let world = rig.depth(&[([0, 0, 32, 24], near), ([32, 0, 32, 24], close), ([0, 24, 64, 24], far)]);
    // Behind the world it covers: it is drawn over it all the same.
    let hand = rig.depth(&[([16, 12, 8, 8], depth_at(0.2))]);
    let none = GameImages::default();
    let seen = [(3, 3), (40, 3), (3, 40), (20, 15), (15, 15), (20, 20)];
    for (name, images, expected) in [
        ("world", GameImages { depth: Some(&world), ..none }, [near, close, far, near, near, near]),
        (
            "world and hand",
            GameImages { depth: Some(&world), hand_depth: Some(&hand), ..none },
            [near, close, far, depth_at(0.2), near, near],
        ),
        ("cleared", none, [0.0; 6]),
    ] {
        let (read, drawn) = rig.effect(&mut packs, "mine:show", images);
        assert_eq!(read, DepthsRead { world: true, hand: true }, "{name}");
        for (at, depth) in seen.into_iter().zip(expected) {
            let [r, g, b, a] = texel(&drawn, SIZE, at).map(i16::from);
            assert!((r - byte(depth)).abs() <= 1 && [g, b, a] == [r, r, 255], "{name}, {at:?}: {r} for {depth}");
        }
        assert_eq!(texel(&drawn, SIZE, (0, SIZE.1 - 1)), [64, 48, 0, 255], "{name}: size of the frame");
    }

    // Between two texels, where the card can.
    let (_, blended) = rig.effect(&mut packs, "mine:blend", GameImages { depth: Some(&world), ..none });
    let blends = rig.device.features().contains(wgpu::Features::FLOAT32_FILTERABLE);
    let expected = if blends { (near + close) / 2.0 } else { close };
    let found = i16::from(texel(&blended, SIZE, (5, 3))[0]);
    assert!((found - byte(expected)).abs() <= 1, "{found} for {expected}, blending: {blends}");

    let (read, _) = rig.effect(&mut packs, "mine:red", none);
    assert_eq!(read, DepthsRead::default(), "an effect that reads no depth changes nothing to those of the frame");
}

/// The program of a pack that lays the depth of the hand over the world's takes the place of ours, rows as in the game.
#[test]
fn the_depth_of_the_hand_is_laid_by_the_pack() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let lay = "#version 450
uniform sampler2D InSampler;
void main() {
    float depth = texelFetch(InSampler, ivec2(gl_FragCoord.xy), 0).r;
    if (depth == 0.0) { discard; }
    gl_FragDepth = gl_FragCoord.y < 36.0 ? 1.0 : depth * 0.5;
}
";
    let show = fragment("uniform sampler2D ASampler;", "vec4(texture(ASampler, at).rrr, 1.0)");
    let shown = effect("", &[pass("mine:show", &["A~minecraft:main"], MAIN, "")]);
    let shows = [("assets/mine/shaders/show.fsh", show.as_str()), ("assets/mine/post_effect/show.json", &shown)];
    let program = [("assets/minecraft/shaders/core/integrate_depth.fsh", lay)];
    let hand = rig.depth(&[([16, 4, 8, 16], 0.5)]);
    for (name, files, laid) in
        [("ours", shows.to_vec(), false), ("theirs", [shows.as_slice(), &program].concat(), true)]
    {
        let mut packs = effects_from(&install, &format!("lay-{name}"), &files);
        let number = packs.number("mine:show").expect("effect of the pack");
        rig.prepare(&mut packs, &mut vec![Effect::Pack(number)], Moments::default());
        rig.send();
        let world = rig.depth(&[([0, 0, 64, 48], 0.125)]);
        let mut enc = rig.device.create_command_encoder(&Default::default());
        assert_eq!(packs.copies.lay_hand_depth(&rig.device, &mut enc, &hand, &world), laid, "{name}");
        rig.queue.submit([enc.finish()]);
        let depths = rig.depths(&world);
        let found = [(3, 3), (20, 5), (20, 15), (20, 22)].map(|(x, y)| depths[(y * SIZE.0 + x) as usize]);
        assert_eq!(found, if laid { [0.125, 0.25, 1.0, 0.125] } else { [0.125; 4] }, "{name}");
        let images = GameImages { depth: Some(&world), hand_depth: (!laid).then_some(&hand), outline: None };
        let (_, drawn) = rig.effect(&mut packs, "mine:show", images);
        for (at, depth) in [(20, 5), (20, 15)].into_iter().zip(if laid { [0.25, 1.0] } else { [0.5, 0.5] }) {
            let found = i16::from(texel(&drawn, SIZE, at)[0]);
            assert!((found - byte(depth)).abs() <= 1, "{name}, {at:?}: {found} for {depth}");
        }
    }
}

/// Outlines and menu blur drawn from the files of the game by the path of the packs, and by ours: the same images, but
/// for the rounding of a byte. The packs had no say in either.
#[test]
fn the_outlines_and_the_menu_blur_of_the_game_draw_like_ours() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let mut packs = effects_of(over(&install, &witness_pack(&install, "sh08")));
    let image = test_image(SIZE, 0x2545_f491);
    let same = |name: &str, theirs: &[u8], ours: &[u8]| {
        let (differing, largest) = difference(theirs, ours);
        let share = 100.0 * differing as f64 / ours.len() as f64;
        eprintln!("{name}: {share:.3} % of the bytes differ, by {largest} at most");
        assert!(largest <= 1 && share < 2.0, "{name}: {largest} levels, {share:.3} % of the bytes");
        assert!(difference(ours, &image).0 > 0, "{name}: nothing drawn");
    };
    for (name, drawn) in [("shapes", silhouettes()), ("noise", test_image(SIZE, 5))] {
        let (by, ours) = rig.outline(None, (&image, &drawn), None);
        assert_eq!(by, Drawn::Ours);
        let (by, theirs) = rig.outline(Some(&mut packs), (&image, &drawn), None);
        assert_eq!(by, Drawn::Packs);
        let laid = packs.copies.bound(FullScreen::Outline, &rig.device, &rig.depth(&[]));
        assert!(laid.is_some(), "not laid by the pack");
        same(name, &theirs, &ours);
        let alpha = |image: &[u8]| image.iter().skip(3).step_by(4).copied().collect::<Vec<_>>();
        assert!(alpha(&ours) == alpha(&image) && alpha(&theirs) == alpha(&image), "{name}: the frame keeps its alpha");
    }
    let (by, ours) = rig.menu(None, &image, true);
    assert_eq!(by, Drawn::Ours);
    let (by, theirs) = rig.menu(Some(&mut packs), &image, true);
    assert_eq!(by, Drawn::Packs);
    same("menu", &theirs, &ours);
    assert!(packs.take_failure().is_none());
}

/// A pack draws the outlines from the silhouettes, the frame and the depth of the world, and lays them with its own
/// program, rows as in the game.
#[test]
fn a_pack_draws_the_outlines_its_way() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    // The depth in the bottom row of the screen, the silhouettes in blue, the frame along the left side.
    let program = fragment(
        "uniform sampler2D ASampler, BSampler, CSampler;",
        "gl_FragCoord.y < 1.0 ? vec4(texture(CSampler, at).rrr, 1.0)
        : texture(ASampler, at).a > 0.0 ? vec4(0.0, 0.0, 1.0, 1.0)
        : at.x < 0.1 ? vec4(texture(BSampler, at).bgr, 1.0) : vec4(0.0)",
    );
    let inputs = ["A=minecraft:entity_outline", "B=minecraft:main", "C~minecraft:main"];
    let passes = [pass("mine:made", &inputs, "mine:made", ""), pass("mine:copy", &["A=mine:made"], OUTLINE, "")];
    let chain = effect(r#""mine:made":{}"#, &passes);
    let copy = fragment("uniform sampler2D ASampler;", "texture(ASampler, at)");
    let lay = "#version 450
layout(location = 0) out vec4 colour;
uniform sampler2D InSampler;
void main() {
    vec4 made = texelFetch(InSampler, ivec2(gl_FragCoord.xy), 0);
    colour = gl_FragCoord.y >= 47.0 ? vec4(0.0, 1.0, 0.0, 1.0) : made;
}
";
    let files = [
        (OUTLINE_FILE, chain.as_str()),
        ("assets/mine/shaders/made.fsh", &program),
        ("assets/mine/shaders/copy.fsh", &copy),
        ("assets/minecraft/shaders/core/blit_screen.fsh", lay),
    ];
    let mut packs = effects_from(&install, "outline", &files);
    // Blue, green, red, alpha.
    let image = [40, 80, 120, 255].repeat((SIZE.0 * SIZE.1) as usize);
    let world = rig.depth(&[([0, 40, 64, 8], 0.5)]);
    let (by, drawn) = rig.outline(Some(&mut packs), (&image, &silhouettes()), Some(&world));
    assert_eq!(by, Drawn::Packs);
    for (what, at, expected) in [
        ("silhouette", (12, 10), [0, 0, 255, 255]),
        ("the one below", (40, 30), [0, 0, 255, 255]),
        ("the frame, read by the effect", (3, 30), [40, 80, 120, 255]),
        ("the frame as it was", (40, 10), [120, 80, 40, 255]),
        ("top row, laid by the pack", (40, 0), [0, 255, 0, 255]),
    ] {
        assert_eq!(texel(&drawn, SIZE, at), expected, "{what}");
    }
    let [r, g, b, _] = texel(&drawn, SIZE, (40, 47)).map(i16::from);
    assert!((r - 128).abs() <= 1 && [g, b] == [r, r], "bottom row, depth of the world: {r} {g} {b}");

    // The silhouettes are not for the effects of the frame: not applied, and the outlines go on.
    let number = packs.number(OUTLINE).expect("effect of the pack");
    let mut list = vec![Effect::Pack(number)];
    let read = rig.prepare(&mut packs, &mut list, Moments { outline: true, ..Default::default() });
    assert_eq!((list, read), (Vec::new(), DepthsRead { world: true, hand: false }));
    assert_eq!((packs.refusal(number), packs.take_failure()), (None, None));
    rig.send();
}

/// What becomes of the outlines and of the menu blur when the effect of the pack cannot be drawn: hidden, faulty or naming
/// an image it is not given, the silhouettes stay as they are and nothing is blurred, the packs being given up for the
/// last two; drawn by the game alone, or impossible to draw for the game too, our own takes its place.
#[test]
fn what_follows_an_outline_or_a_menu_blur_that_fails() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let red = fragment("", "vec4(1.0, 0.0, 0.0, 1.0)");
    let level = fragment("uniform sampler2D ASampler;", "vec4(textureQueryLod(ASampler, at), 0.0, 1.0)");
    let depth = fragment("uniform sampler2D ASampler;", "texture(ASampler, at)");
    let reads = fragment("layout(std140) uniform Step { float amount; };", "vec4(amount)");
    let common = [
        ("assets/mine/shaders/red.fsh", red.as_str()),
        ("assets/mine/shaders/level.fsh", &level),
        ("assets/mine/shaders/depth.fsh", &depth),
        ("assets/mine/shaders/reads.fsh", &reads),
        ("assets/mine/shaders/faulty.fsh", "mistake"),
    ];
    let hidden = r#"{"pack":{"description":"t"},
        "filter":{"block":[{"path":"post_effect/blur.json"},{"path":"post_effect/entity_outline.json"}]}}"#;
    let one = |fragment: &str, input: &str| effect("", &[pass(fragment, &[input], MAIN, r#""Step":[]"#)]);
    let image = test_image(SIZE, 9);
    let shapes = silhouettes();
    let (_, our_outline) = rig.outline(None, (&image, &shapes), None);
    let (_, our_blur) = rig.menu(None, &image, true);
    let bare = |(&[b, g, r, a], &[red, green, blue, alpha]): (&[u8; 4], &[u8; 4])| {
        let share = f32::from(alpha) / 255.0;
        let over = |under: u8, over: u8| (f32::from(over) * share + f32::from(under) * (1.0 - share)).round() as u8;
        [over(b, blue), over(g, green), over(r, red), a]
    };
    let bare: Vec<u8> = image.as_chunks::<4>().0.iter().zip(shapes.as_chunks::<4>().0).flat_map(bare).collect();
    let cases = [
        ("hidden", String::new(), Drawn::Nobody, false),
        ("unreadable", "{".into(), Drawn::Nobody, false),
        ("faulty", one("mine:faulty", "A=minecraft:main"), Drawn::Nobody, true),
        ("another image", one("mine:red", "A=mine:stranger"), Drawn::Nobody, true),
        ("not translated", one("mine:level", "A=minecraft:main"), Drawn::Ours, false),
        ("block without a value", one("mine:reads", "A=minecraft:main"), Drawn::Ours, false),
    ];
    for (n, (name, text, by, given_up)) in cases.iter().enumerate() {
        for (moment, file) in [("outline", OUTLINE_FILE), ("menu", BLUR_FILE)] {
            let changed = if *name == "hidden" { ("pack.mcmeta", hidden) } else { (file, text.as_str()) };
            let files = [&common[..], &[changed]].concat();
            let mut packs = effects_from(&install, &format!("fails-{moment}-{n}"), &files);
            for again in [false, true] {
                let ((drawn, got), ours, nobody) = if moment == "outline" {
                    (rig.outline(Some(&mut packs), (&image, &shapes), None), &our_outline, &bare)
                } else {
                    (rig.menu(Some(&mut packs), &image, true), &our_blur, &image)
                };
                assert_eq!(drawn, *by, "{moment}, {name}");
                let (_, largest) = difference(&got, if *by == Drawn::Nobody { nobody } else { ours });
                assert!(largest <= 1, "{moment}, {name}: {largest} levels");
                assert_eq!(packs.take_failure().is_some(), *given_up && !again, "{moment}, {name}: packs given up");
            }
        }
    }

    // Depth of the silhouettes: they have none.
    let own_depth = effect("", &[pass("mine:depth", &["A~minecraft:entity_outline"], OUTLINE, "")]);
    let mut packs = effects_from(&install, "fails-depth", &[&common[..], &[(OUTLINE_FILE, &own_depth)]].concat());
    let (drawn, got) = rig.outline(Some(&mut packs), (&image, &shapes), None);
    assert_eq!((drawn, packs.take_failure(), difference(&got, &our_outline).0), (Drawn::Ours, None, 0));
    assert_eq!(packs.refusal(packs.number(OUTLINE).expect("effect of the pack")), Some(Refusal::Ignored));
    // An effect that leaves the silhouettes alone: they are laid as they are, over what it drew.
    let elsewhere = effect("", &[pass("mine:red", &[], MAIN, "")]);
    let mut packs = effects_from(&install, "fails-elsewhere", &[&common[..], &[(OUTLINE_FILE, &elsewhere)]].concat());
    let (drawn, got) = rig.outline(Some(&mut packs), (&image, &shapes), None);
    assert_eq!((drawn, texel(&got, SIZE, (2, 2))), (Drawn::Nobody, [255, 0, 0, 255]));
    let [_, green, ..] = texel(&got, SIZE, (40, 30));
    assert!((99..=101).contains(&green), "half transparent silhouette: {green}");
}

/// What the menu blur of a pack keeps from one frame to the next is still there when the menu opens again.
#[test]
fn the_menu_blur_keeps_its_images_between_menus() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let plus = fragment(
        "uniform sampler2D ASampler; layout(std140) uniform Step { float amount; };",
        "texture(ASampler, at) + vec4(amount, 0.0, 0.0, 0.0)",
    );
    let show = fragment("uniform sampler2D ASampler;", "vec4(texture(ASampler, at).rgb, 1.0)");
    let step = r#""Step":[{"type":"float","value":0.0392156863}]"#;
    let trail = effect(
        r#""mine:kept":{"persistent":true,"clear_color":[0,0,0,1]},"mine:short":{}"#,
        &[
            pass("mine:plus", &["A=mine:kept"], "mine:kept", step),
            pass("mine:show", &["A=mine:kept"], "mine:short", ""),
            pass("mine:show", &["A=mine:short"], MAIN, ""),
        ],
    );
    let files =
        [(BLUR_FILE, trail.as_str()), ("assets/mine/shaders/plus.fsh", &plus), ("assets/mine/shaders/show.fsh", &show)];
    let mut packs = effects_from(&install, "menu", &files);
    let number = packs.number("minecraft:blur").expect("effect of the pack");
    let frames = [(true, 10, 3), (true, 20, 3), (false, 0, 1), (false, 0, 1), (true, 30, 3)];
    for (n, (open, red, images)) in frames.into_iter().enumerate() {
        let (_, drawn) = rig.menu(Some(&mut packs), &black(), open);
        assert_eq!(texel(&drawn, SIZE, (5, 5)), [red, 0, 0, 255], "frame {n}");
        assert_eq!(packs.images(number), images, "frame {n}: images on the card");
    }
    // Asked for as an effect of the frame too, then dropped: what it kept goes, menu open or not.
    for open in [false, true] {
        rig.menu(Some(&mut packs), &black(), true);
        rig.prepare(&mut packs, &mut vec![Effect::Pack(number)], Moments::default());
        if !open {
            rig.prepare(&mut packs, &mut Vec::new(), Moments::default());
            assert_eq!(packs.images(number), 0);
        }
        let (_, drawn) = rig.menu(Some(&mut packs), &black(), true);
        assert_eq!(texel(&drawn, SIZE, (5, 5)), [10, 0, 0, 255], "menu open meanwhile: {open}");
    }
}

/// `/posteffect` with an effect that has a moment of its own and names an image it is not given: only ignored. The
/// packs go when its moment comes.
#[test]
fn an_effect_of_the_frame_that_names_another_image_is_only_ignored() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let red = fragment("", "vec4(1.0, 0.0, 0.0, 1.0)");
    let stranger = effect("", &[pass("mine:red", &["A=mine:stranger"], MAIN, "")]);
    let moments = [
        (OUTLINE, OUTLINE_FILE, Moments { outline: true, ..Default::default() }),
        ("minecraft:blur", BLUR_FILE, Moments { menu: true, ..Default::default() }),
    ];
    for (n, (id, file, moment)) in moments.into_iter().enumerate() {
        let files = [(file, stranger.as_str()), ("assets/mine/shaders/red.fsh", &red)];
        let mut packs = effects_from(&install, &format!("stranger-{n}"), &files);
        let mut list = vec![Effect::Pack(packs.number(id).expect("effect of the pack"))];
        rig.prepare(&mut packs, &mut list, Moments::default());
        assert_eq!((list, packs.take_failure()), (Vec::new(), None), "{id}");
        rig.prepare(&mut packs, &mut Vec::new(), moment);
        assert!(packs.take_failure().is_some(), "{id}: packs kept");
    }
}

/// Out of a world, the programs read the hour 0, not that of the world left last.
#[test]
fn the_hour_is_nought_out_of_a_world() {
    assert_eq!(time_for_effects((6000, 0.5), false), (6000, 0.5));
    assert_eq!(time_for_effects((6000, 0.5), true), (0, 0.0));
}

/// The copies of improved transparency with the programs of a pack: those of the game copy every number where it was, and
/// those of a pack take the place of ours.
#[test]
fn the_copies_of_improved_transparency_are_drawn_by_the_pack() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let transparency = Moments { transparency: Some(Mat4::IDENTITY), ..Default::default() };
    let depths = rig.depth(&[([3, 5, 20, 11], 0.75), ([40, 30, 9, 18], 0.125)]);
    let expected = rig.depths(&depths);
    let mut witness = effects_of(over(&install, &witness_pack(&install, "sh08-copies")));
    assert!(witness.copies.of_transparency());
    rig.prepare(&mut witness, &mut Vec::new(), transparency);
    rig.send();

    // Four numbers a texel, some of them negative or beyond 1.
    let numbers: Vec<f32> = (0..SIZE.0 * SIZE.1 * 4).map(|i| (i as f32 - 5000.0) * 0.37).collect();
    let desc = image_of(wgpu::TextureFormat::Rgba32Float);
    let given =
        rig.device.create_texture_with_data(&rig.queue, &desc, Default::default(), bytemuck::cast_slice(&numbers));
    let copied = rig.device.create_texture(&desc);
    let (given, view) = (given.create_view(&Default::default()), copied.create_view(&Default::default()));
    let clouds = rig.depth(&[]);
    let mut enc = rig.device.create_command_encoder(&Default::default());
    for (copy, image) in [(FullScreen::Bounds, &given), (FullScreen::CloudDepth, &depths)] {
        let mut pass = frame_pass(&mut enc, &view, Some(&clouds));
        assert!(witness.copies.draw(copy, &rig.device, &mut pass, image), "{copy:?}");
    }
    let row = SIZE.0 * 16;
    let buffer = rig.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * SIZE.1),
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
    let to = wgpu::TexelCopyBufferInfo { buffer: &buffer, layout };
    enc.copy_texture_to_buffer(copied.as_image_copy(), to, copied.size());
    rig.queue.submit([enc.finish()]);
    let read = crate::render::upload::tests::read(&rig.device, &rig.queue, &buffer);
    let numbers: &[u8] = bytemuck::cast_slice(&numbers);
    assert!(read == numbers, "bounds, which the copy of the depth leaves alone");
    assert!(rig.depths(&clouds) == expected, "depth for the clouds");

    let half = "#version 450
uniform sampler2D InSampler;
void main() {
    float depth = texelFetch(InSampler, ivec2(gl_FragCoord.xy), 0).r;
    gl_FragDepth = gl_FragCoord.y < 10.0 ? 1.0 : depth * 0.5;
}
";
    let mut halves = effects_from(&install, "copies", &[("assets/minecraft/shaders/core/blit_depth.fsh", half)]);
    rig.prepare(&mut halves, &mut Vec::new(), transparency);
    rig.send();
    let mut oit = Oit::new(&rig.device, FORMAT);
    oit.ensure(&rig.device, SIZE, &depths);
    for (name, packs) in [("ours", None), ("game's", Some(&witness)), ("halves", Some(&halves))] {
        let water_depth = packs.and_then(|p| p.copies.bound(FullScreen::WaterDepth, &rig.device, &depths));
        assert_eq!(water_depth.is_some(), packs.is_some(), "{name}");
        oit.copies_of_packs = CopiesOfPacks { water_depth, ..Default::default() };
        let mut enc = rig.device.create_command_encoder(&Default::default());
        drop(oit.begin_water_mask(&mut enc, None));
        rig.queue.submit([enc.finish()]);
        let got = rig.depths(oit.terrain_depth());
        if name == "halves" {
            let found = [(5, 7), (42, 32), (42, 40), (5, 47)].map(|(x, y)| got[(y * SIZE.0 + x) as usize]);
            assert_eq!(found, [0.375, 0.0625, 1.0, 1.0]);
        } else {
            assert!(got == expected, "{name}");
        }
    }
}

/// The outlines are made from the world alone and laid after the hand and what is drawn over it, after the image taken for
/// the icon of the world, and before the screen effects and the interface. There is no frame without a window: the order
/// is read in the source. They were laid before the hand, which hid them, and were in the icon.
#[test]
fn the_outlines_are_laid_over_the_hand() {
    let source = include_str!("../render/frame.rs").replace("\r\n", "\n");
    let block = |from: &str, to: &str| {
        let start = source.find(from).unwrap_or_else(|| panic!("no longer there: {from}"));
        &source[start..start + source[start..].find(to).expect("end")]
    };
    let hand = "self.encode_hand_and_screen_effects(";
    let (icon, lay, interface) = ("self.encode_world_icon_copy(", "self.encode_outline(", "self.encode_interface(");
    ordered(&source, &["self.draw_oit(", "packs.outline(", "        if post {\n"]);
    ordered(block("        if post {\n", "\n        }\n"), &[hand, icon, lay, "lay_hand_depth(", "self.post_fx.run("]);
    ordered(block("    fn encode_hand_and_interface(", "\n    }\n"), &["if !post {", hand, lay, interface]);
    ordered(block("    fn encode_hand_icon_and_interface(", "\n    }\n"), &[hand, icon, lay, interface]);
    assert_eq!(source.matches(lay).count(), 3, "laid once in a frame");
}

/// The fog a program reads is the one of the world while it is drawn, for the outlines; there is none after.
#[test]
fn the_fog_of_the_world_is_given_with_it() {
    let fog = std::array::from_fn(|i| i as f32);
    let bytes: Vec<u8> = fog.iter().flat_map(|f: &f32| f.to_le_bytes()).collect();
    assert_eq!(FrameValues { fog: Some(fog), ..VALUES }.block("Fog"), Some(bytes));
}

/// These parts of `text` come in this order.
fn ordered(text: &str, order: &[&str]) {
    let place = |part: &&str| text.find(part).unwrap_or_else(|| panic!("not there: {part}"));
    let places: Vec<usize> = order.iter().map(place).collect();
    assert!(places.is_sorted(), "{order:?}: {places:?}");
}

/// Names seen through walls and traces always in front hide the clouds, the rain and the border, not the reverse, with
/// improved transparency or without.
#[test]
fn what_shows_through_walls_comes_after_the_weather() {
    let source = include_str!("../render/frame.rs");
    let last = "self.draw_over_the_world(";
    let weather = ["self.sky.draw_clouds(", "self.weather.draw(", "self.weather.wall.draw("];
    ordered(source, &[&weather[..], &[last, "self.draw_oit("]].concat());
    let after_composition = &source[source.find("self.draw_oit(").expect("checked just above")..];
    assert_eq!((source.matches(last).count(), after_composition.matches(last).count()), (2, 1));
    assert!(!source.contains("draw_see_through("), "drawn elsewhere too");
    let texts = "self.pack_draws(Family::WorldText, Layer::Front, ";
    assert!(!source.contains(texts), "those of the packs too");
    let order = ["fn draw_over_the_world(", texts, ".draw_see_through(", ".draw_front_lines("];
    ordered(include_str!("../render/oit_draw.rs"), &order);
}

/// Camera at the origin looking towards negative z, without fog, for the debug lines.
fn view_camera(rig: &Rig) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    // Layout of the camera in debug_lines.wgsl: projection first, fog distances in words 36 to 39.
    let mut words = [0.0f32; 64];
    let projection = crate::render::perspective(70.0, SIZE.0 as f32 / SIZE.1 as f32, NEAR, FAR);
    words[..16].copy_from_slice(&projection.to_cols_array());
    words[36..40].copy_from_slice(&[1e9, 2e9, 1e9, 2e9]);
    let (contents, usage) = (bytemuck::cast_slice(&words), wgpu::BufferUsages::UNIFORM);
    let desc = wgpu::util::BufferInitDescriptor { label: None, contents, usage };
    let camera = rig.device.create_buffer_init(&desc);
    let uniform = wgpu::BufferBindingType::Uniform;
    let uniform = wgpu::BindingType::Buffer { ty: uniform, has_dynamic_offset: false, min_binding_size: None };
    let map = wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
    let visibility = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let entries = [(0, uniform), (7, map), (8, filtering)]
        .map(|(binding, ty)| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None });
    let desc = wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries };
    let layout = rig.device.create_bind_group_layout(&desc);
    let lightmap = rig.device.create_texture(&image_of(FORMAT)).create_view(&Default::default());
    let sampler = rig.device.create_sampler(&Default::default());
    let entries = &[
        wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&lightmap) },
        wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Sampler(&sampler) },
    ];
    let group = rig.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries });
    (layout, group)
}

/// Debug lines filled by `fill` and drawn by `draw` over a grey frame with this depth: the image.
fn debug_lines(
    rig: &Rig,
    depth: &wgpu::TextureView,
    fill: impl Fn(&mut DebugLines),
    draw: impl Fn(&DebugLines, &mut wgpu::RenderPass<'_>),
) -> Vec<u8> {
    let (layout, camera) = view_camera(rig);
    let mut lines = DebugLines::new(&rig.device, &layout, FORMAT);
    fill(&mut lines);
    lines.upload_geometry(&rig.device, &rig.queue, &mut Uploader::new(&rig.device, false), SIZE);
    let frame = TestFrame::new(&rig.device, SIZE, FORMAT);
    frame.fill(&rig.queue, &GREY.repeat((SIZE.0 * SIZE.1) as usize));
    let mut enc = rig.device.create_command_encoder(&Default::default());
    {
        let mut pass = frame_pass(&mut enc, &frame.view, Some(depth));
        pass.set_bind_group(0, &camera, &[]);
        draw(&lines, &mut pass);
    }
    rig.queue.submit([enc.finish()]);
    frame.read(&rig.device, &rig.queue)
}

const GREY: [u8; 4] = [90, 90, 90, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [127, 127, 255, 255];

/// The 3D crosshair is one block away in the depth that an effect reads, border and colours, and the hand hides it where
/// it is nearer. It was drawn over everything and left no depth.
#[test]
fn the_3d_crosshair_is_in_the_depth_of_the_hand() {
    let Some(rig) = Rig::new() else { return };
    // Axes of 7 texels from the middle of the frame, x to the right and y upwards.
    let crosshair = |rig: &Rig, hand: &wgpu::TextureView| {
        let image =
            debug_lines(rig, hand, |l| l.add_crosshair(180.0, 0.0, 20), |l, pass| l.draw(pass, Layer::Crosshair));
        (image, rig.depths(hand))
    };
    let at = |depths: &[f32], (x, y): (u32, u32)| depths[(y * SIZE.0 + x) as usize];
    let one_block = |depth: f32| (depth - depth_at(1.0)).abs() < 1e-3;

    let (image, depths) = crosshair(&rig, &rig.depth(&[]));
    for (place, color) in [((36, 23), RED), ((36, 22), BLACK), ((31, 19), GREEN), ((30, 19), BLACK)] {
        assert_eq!(texel(&image, SIZE, place), color, "{place:?}");
        assert!(one_block(at(&depths, place)), "{place:?}: {} for {}", at(&depths, place), depth_at(1.0));
    }
    assert_eq!((texel(&image, SIZE, (5, 5)), at(&depths, (5, 5))), (GREY, 0.0));

    let (near, far) = (depth_at(0.5), depth_at(2.0));
    let (image, depths) = crosshair(&rig, &rig.depth(&[([0, 0, 36, 48], far), ([36, 0, 28, 48], near)]));
    assert_eq!([(34, 23), (37, 23)].map(|place| texel(&image, SIZE, place)), [RED, GREY]);
    assert!(one_block(at(&depths, (34, 23))) && at(&depths, (37, 23)) == near);
}

/// The axes of the 3D crosshair are those of the world, whatever the way the camera looks.
#[test]
fn the_3d_crosshair_turns_with_the_camera() {
    let Some(rig) = Rig::new() else { return };
    for (yaw, axis, color) in [(0.0, 0, RED), (180.0, 0, RED), (90.0, 2, BLUE), (270.0, 2, BLUE)] {
        let side = crate::camera::axes(yaw, 0.0).0[axis];
        assert!(side.abs() > 0.99, "{yaw}: {side}");
        let fill = |l: &mut DebugLines| l.add_crosshair(yaw, 0.0, 20);
        let image = debug_lines(&rig, &rig.depth(&[]), fill, |l, pass| l.draw(pass, Layer::Crosshair));
        let seen = [36, 27].map(|x| texel(&image, SIZE, (x, 23)));
        assert_eq!(seen, if side > 0.0 { [color, GREY] } else { [GREY, color] }, "{yaw}");
    }
}

/// The traces always in front are in the depth of the world when an effect reads it, over what they hide; without one, that
/// depth stays as it is.
#[test]
fn the_traces_always_in_front_are_in_the_depth_read() {
    let Some(rig) = Rig::new() else { return };
    let fill = |l: &mut DebugLines| l.line(Layer::Front, [-1.0, 0.0, -4.0], [1.0, 0.0, -4.0], 0xffff_0000, 2.0);
    let wall = depth_at(0.5);
    for depth_read in [true, false] {
        let world = rig.depth(&[([0, 0, 64, 48], wall)]);
        let image = debug_lines(&rig, &world, fill, |l, pass| l.draw_front_lines(pass, depth_read));
        assert_eq!(texel(&image, SIZE, (32, 23)), RED);
        let depths = rig.depths(&world);
        let (trace, beside) = (depths[(23 * SIZE.0 + 32) as usize], depths[(5 * SIZE.0 + 32) as usize]);
        let expected = if depth_read { depth_at(4.0) } else { wall };
        assert!((trace - expected).abs() < 1e-3 && beside == wall, "{depth_read}: {trace} for {expected}, {beside}");
    }
}

/// The 3D crosshair has a camera without the fog or the sway of the world, whether the hand is shown or not. Read in the
/// source, like the order of the frame. In lava or powder snow it took the colour of the fog, and it swayed in spectator mode.
#[test]
fn the_3d_crosshair_has_neither_fog_nor_sway() {
    let source = include_str!("../render/frame.rs");
    let set = "if self.view.hand || self.debug_lines.shows_crosshair() {";
    ordered(source, &[set, "uniform.overlay(", "set(CAM_TOTEM,"]);
    let drawn = &source[source.find("debug_lines.has(crate::debug_render::Layer::Crosshair)").expect("drawn")..];
    ordered(drawn, &["set_bind_group(0, &self.totem_bind,", "Layer::Crosshair);"]);
}

/// Once the world is left nothing fills the debug lines any more: they are cleared with it, and no list is drawn again. The
/// 3D crosshair stayed in the middle of the title screen, of the list of servers and of the loading screens.
#[test]
fn the_3d_crosshair_leaves_with_the_world() {
    let Some(rig) = Rig::new() else { return };
    let (layout, camera) = view_camera(&rig);
    let mut lines = DebugLines::new(&rig.device, &layout, FORMAT);
    let frame_of = |lines: &mut DebugLines| {
        lines.upload_geometry(&rig.device, &rig.queue, &mut Uploader::new(&rig.device, false), SIZE);
        let frame = TestFrame::new(&rig.device, SIZE, FORMAT);
        frame.fill(&rig.queue, &GREY.repeat((SIZE.0 * SIZE.1) as usize));
        let mut enc = rig.device.create_command_encoder(&Default::default());
        {
            let mut pass = frame_pass(&mut enc, &frame.view, Some(&rig.depth(&[])));
            pass.set_bind_group(0, &camera, &[]);
            for layer in [Layer::Depth, Layer::Front, Layer::Crosshair] {
                lines.draw(&mut pass, layer);
            }
        }
        rig.queue.submit([enc.finish()]);
        frame.read(&rig.device, &rig.queue)
    };
    let grey = GREY.repeat((SIZE.0 * SIZE.1) as usize);
    lines.add_crosshair(180.0, 0.0, 20);
    lines.line(Layer::Front, [-1.0, 0.5, -4.0], [1.0, 0.5, -4.0], 0xffff_0000, 2.0);
    // A menu fills nothing: the lists are drawn again as they are.
    for _ in 0..2 {
        assert!(lines.shows_crosshair() && frame_of(&mut lines) != grey);
    }
    lines.clear();
    assert!(!lines.shows_crosshair() && frame_of(&mut lines) == grey);

    // What the renderer does when the world is left.
    let source = include_str!("../render/column_upload.rs").replace("\r\n", "\n");
    let left = &source[source.find("    pub fn clear(&mut self) {").expect("the world is left")..];
    ordered(&left[..left.find("\n    }\n").expect("end")], &["self.debug_lines.clear();"]);
}

/// The panorama covers the world, a server's new configuration included, during which the world is still there: neither
/// the hand, the fire, the 3D crosshair, the pumpkin nor the outlines are drawn over it. Read in the source.
#[test]
fn nothing_of_the_world_is_drawn_over_the_panorama() {
    let source = include_str!("../render/frame.rs").replace("\r\n", "\n");
    let body = |of: &str| {
        let start = source.find(of).unwrap_or_else(|| panic!("no longer there: {of}"));
        &source[start..start + source[start..].find("\n    }\n").expect("end")]
    };
    let hand = body("    fn encode_hand_and_screen_effects(");
    ordered(hand, &["if self.show_panorama {\n            return;", "draw_hand(", "draw_screen(", "Layer::Crosshair"]);
    ordered(body("    fn encode_outline("), &["if !self.shows_glow() {\n            return;", "composite("]);
    ordered(body("    fn shows_glow("), &["!self.show_panorama && ", ".has_glow()"]);
    ordered(body("    fn encode_interface("), &["filter(|_| !self.show_panorama)", "draw_gui("]);
    assert_eq!(source.matches(".has_glow()").count(), 1, "asked elsewhere too");
}
