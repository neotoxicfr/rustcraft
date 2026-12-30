//! Shaders of the game and of packs translated for our cards: all of them without a card, then small images drawn by
//! the cards of this machine and compared with what the game's own rules give.

use rc_data::shader_table::{Component, Pipeline, ResourceKind};
use rc_testdata::need;

use crate::tests_ecarts_sh03::{Data, cases, game_under_a_copy, judge, passes, pipeline, sources};
use crate::{Content, Judge, Orientation, SlotKind, Sources, TEXELS_PER_ROW, Translated, cache};

/// With an empty cache of its own.
fn translator(test: &str) -> Option<Judge> {
    let mut judge = judge()?;
    judge.cache = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-translate-{test}")));
    Some(judge)
}

const SCREEN: Orientation<'_> = Orientation::Screen { images: &[] };

fn one(
    judge: &Judge,
    pipeline: &Pipeline,
    sources: &Sources,
    orientation: Orientation<'_>,
    dx12: bool,
) -> Result<Translated, String> {
    judge.translate(&[pipeline], sources, orientation, dx12).pop().expect("one answer")
}

/// What wgpu does with a module, without a card.
fn written(module: &naga::Module, dx12: bool) -> Result<(), String> {
    use naga::back::{hlsl, spv};
    use naga::valid::{Capabilities, ValidationFlags, Validator};
    let info =
        Validator::new(ValidationFlags::all(), Capabilities::all()).validate(module).map_err(|e| e.to_string())?;
    if !dx12 {
        let written = spv::write_vec(module, &info, &spv::Options::default(), None);
        return written.map(|_| ()).map_err(|e| format!("Vulkan: {e}"));
    }
    let options =
        hlsl::Options { shader_model: hlsl::ShaderModel::V5_1, fake_missing_bindings: true, ..Default::default() };
    let mut text = String::new();
    let mut writer = hlsl::Writer::new(&mut text, &options, &hlsl::PipelineOptions { entry_point: None, multisampled: false });
    writer.write(module, &info, None).map(|_| ()).map_err(|e| format!("DX12: {e}"))
}

fn both(translated: &Translated, dx12: bool) -> Result<(), String> {
    written(&translated.vertex, dx12)?;
    written(&translated.fragment, dx12)
}

/// Every pipeline and every pass of the game is translated, and can be written for Vulkan and for DX12.
#[test]
fn the_shaders_of_the_game_are_translated() {
    let (Some(judge), Some((table, copy))) = (translator("game"), game_under_a_copy("translate")) else { return };
    let images = ["InSampler", "InDepthSampler", "WaterMaskSampler"];
    let core: Vec<&Pipeline> = table.pipelines.iter().collect();
    let effects: Vec<Pipeline> = copy.sources.chains.iter().flat_map(|(id, chain)| passes(id, chain)).collect();
    let effects: Vec<&Pipeline> = effects.iter().collect();
    assert_eq!((core.len(), effects.len()), (286, 24));
    // The compiler drops the inputs that a program does not use: a name twice in a row, where the second place depends on
    // the first, could not be told from what is left.
    for buffers in core.iter().map(|pipeline| &pipeline.vertex_buffers) {
        let names: Vec<_> = buffers.iter().flat_map(|buffer| &buffer.attributes).map(|a| &a.name).collect();
        assert!(names.windows(2).all(|pair| pair[0] != pair[1]), "{names:?}");
    }
    let mut files = 0;
    let screen = Orientation::Screen { images: &images };
    for (pipelines, orientation, dx12) in [
        (&core, SCREEN, false),
        (&core, screen, false),
        (&core, screen, true),
        (&core, Orientation::Game, false),
        (&core, Orientation::Game, true),
        (&effects, Orientation::Game, false),
        (&effects, Orientation::Game, true),
    ] {
        let translated = judge.translate(pipelines, &copy.sources, orientation, dx12);
        for (pipeline, translated) in pipelines.iter().zip(translated) {
            let name = &pipeline.name;
            let translated = translated.unwrap_or_else(|why| panic!("{name}, {orientation:?}: {why}"));
            both(&translated, dx12).unwrap_or_else(|why| panic!("{name}, {orientation:?}: {why}"));
            // Everything the drawing needs to know is there.
            for slot in &translated.slots {
                let kind = slot.resource.map(|i| pipeline.resources[i].kind);
                match (kind, slot.kind) {
                    (Some(ResourceKind::UniformBlock), SlotKind::Block { size }) => assert!(size > 0, "{name}"),
                    (Some(ResourceKind::Texture), SlotKind::Image { cube, content: Content::Float }) => {
                        assert_eq!(cube, name.ends_with("panorama"), "{name}");
                    }
                    (Some(ResourceKind::Texture), SlotKind::Sampler { comparison: false }) => {}
                    (
                        Some(ResourceKind::InputAttachment),
                        SlotKind::Image { cube: false, content: Content::Float },
                    ) => {}
                    (Some(ResourceKind::TexelBuffer(format)), SlotKind::Storage) => {
                        assert_eq!((format.component, format.count), (Component::Uint32, 4));
                    }
                    (Some(ResourceKind::TexelBuffer(format)), SlotKind::Texels(found)) => assert_eq!(format, found),
                    (None, SlotKind::TargetHeight) => {
                        assert!(matches!(orientation, Orientation::Screen { .. }), "{name}");
                    }
                    other => panic!("{name}: {other:?}"),
                }
                assert!(slot.in_vertex || slot.in_fragment);
            }
            for (location, target) in (0..).zip(&pipeline.targets) {
                let drawn = target.is_some_and(|target| target.write_mask != 0);
                assert!(!drawn || translated.outputs.contains(&location), "{name}: nothing for target {location}");
            }
        }
        // The compiler is not asked again for the other directions.
        let now = std::fs::read_dir(&judge.cache).expect("cache").count();
        if pipelines.len() == core.len() {
            assert!(files == 0 || files == now, "{files} files, then {now}");
            files = now;
        }
    }
}

/// Constructions the game accepts and we do not draw, with the reason.
const NOT_TRANSLATED: &[(&str, &str)] = &[
    ("mat2 in a block", "unsupported matrix stride"),
    ("mat3x2 in a block", "unsupported matrix stride"),
    ("textureQueryLod", "ImageQueryLod"),
    ("array of sampler2D", "S: array, or resource of another kind"),
    ("textureSize(samplerBuffer)", "S: size of a buffer of texels"),
    ("gl_PointCoord", "DX12: Unsupported builtin PointCoord"),
    ("double", "FLOAT64"),
];

#[test]
fn constructions_of_packs_are_translated() {
    let Some(judge) = translator("cases") else { return };
    let mut found = Vec::new();
    let mut translated = 0;
    for (name, _, pipeline, sources) in cases() {
        if judge.pipeline(&pipeline, &sources).is_err() {
            continue;
        }
        for (orientation, dx12) in
            [(SCREEN, false), (SCREEN, true), (Orientation::Game, false), (Orientation::Game, true)]
        {
            match one(&judge, &pipeline, &sources, orientation, dx12).and_then(|t| both(&t, dx12)) {
                Ok(()) => translated += 1,
                Err(why) => found.push((name, why)),
            }
        }
    }
    for (name, why) in &found {
        let known = NOT_TRANSLATED.iter().any(|(n, w)| n == name && why.contains(w));
        assert!(known, "{name}: {why}\nall: {found:#?}");
    }
    // One of them only on DX12.
    assert_eq!((translated, found.len()), (4 * (66 - 7) + 2, 4 * 6 + 2));
}

// --- Images drawn by a card ------------------------------------------------------------------------------------------

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    backend: wgpu::Backend,
}

impl Gpu {
    fn dx12(&self) -> bool {
        self.backend == wgpu::Backend::Dx12
    }
}

/// The card of this machine, through each system it has (software ones do not count).
fn gpus() -> Vec<Gpu> {
    let one = |backends| {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = backends;
        let instance = wgpu::Instance::new(desc);
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options)).ok()?;
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return None;
        }
        let desc = wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).expect("device");
        Some(Gpu { device, queue, backend: adapter.get_info().backend })
    };
    let all: Vec<Gpu> = [wgpu::Backends::VULKAN, wgpu::Backends::DX12].into_iter().filter_map(one).collect();
    need((!all.is_empty()).then_some(all), "hardware GPU adapter").unwrap_or_default()
}

const WIDTH: u32 = 16;
const HEIGHT: u32 = 6;

/// Pixels of an image, in the order of its rows in memory.
type Pixels = Vec<[f32; 4]>;

enum Given {
    Block(Vec<f32>),
    /// Width, texels.
    Image(u32, Pixels),
    Texels(Vec<i32>),
    Wide(Vec<[u32; 4]>),
}

/// Corners of the target: two triangles, front faces of the game (counterclockwise with `y` up).
const FRONT: [[f32; 2]; 6] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0]];

/// Draws `corners` (attribute `Pos`) with back faces left out, on black. One image per target.
fn draw(
    gpu: &Gpu,
    pipeline: &Pipeline,
    translated: &Translated,
    orientation: Orientation<'_>,
    corners: &[[f32; 2]],
    given: &[(&str, Given)],
) -> Vec<Pixels> {
    use wgpu::util::DeviceExt;
    let Gpu { device, queue, .. } = gpu;
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let buffer = |contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage })
    };
    let floats = |values: &[f32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let texture = |width: u32, height, format, bytes: &[u8]| {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let desc = wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        device.create_texture_with_data(queue, &desc, Default::default(), bytes).create_view(&Default::default())
    };

    enum Held {
        Buffer(wgpu::Buffer),
        View(wgpu::TextureView),
        Sampler(wgpu::Sampler),
    }
    let mut layout = Vec::new();
    let mut held = Vec::new();
    for slot in &translated.slots {
        let name = slot.resource.map_or("", |i| &pipeline.resources[i].name);
        let given = given.iter().find(|(n, _)| *n == name).map(|(_, given)| given);
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let image = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let block = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let (ty, what) = match (slot.kind, given) {
            (SlotKind::TargetHeight, None) => {
                (block, Held::Buffer(buffer(&(HEIGHT as f32).to_le_bytes(), wgpu::BufferUsages::UNIFORM)))
            }
            (SlotKind::Block { size }, Some(Given::Block(values))) => {
                assert_eq!(size as usize, 4 * values.len(), "{name}");
                (block, Held::Buffer(buffer(&floats(values), wgpu::BufferUsages::UNIFORM)))
            }
            (SlotKind::Image { cube: false, content: Content::Float }, Some(Given::Image(width, pixels))) => {
                let height = pixels.len() as u32 / width;
                let bytes = floats(pixels.as_flattened());
                (image(float), Held::View(texture(*width, height, wgpu::TextureFormat::Rgba32Float, &bytes)))
            }
            (SlotKind::Sampler { comparison: false }, Some(Given::Image(..))) => {
                let kind = wgpu::SamplerBindingType::NonFiltering;
                (wgpu::BindingType::Sampler(kind), Held::Sampler(device.create_sampler(&Default::default())))
            }
            (SlotKind::Texels(_), Some(Given::Texels(texels))) => {
                let mut texels = texels.clone();
                texels.resize(texels.len().next_multiple_of(TEXELS_PER_ROW as usize), -1);
                let height = texels.len() as u32 / TEXELS_PER_ROW;
                let bytes: Vec<u8> = texels.iter().map(|v| *v as u8).collect();
                let view = texture(TEXELS_PER_ROW, height, wgpu::TextureFormat::R8Sint, &bytes);
                (image(wgpu::TextureSampleType::Sint), Held::View(view))
            }
            (SlotKind::Storage, Some(Given::Wide(texels))) => {
                let bytes: Vec<u8> = texels.as_flattened().iter().flat_map(|v| v.to_le_bytes()).collect();
                let ty = wgpu::BufferBindingType::Storage { read_only: true };
                let ty = wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
                (ty, Held::Buffer(buffer(&bytes, wgpu::BufferUsages::STORAGE)))
            }
            (kind, given) => panic!("{name}: {kind:?}, given: {}", given.is_some()),
        };
        let mut visibility = wgpu::ShaderStages::empty();
        visibility.set(wgpu::ShaderStages::VERTEX, slot.in_vertex);
        visibility.set(wgpu::ShaderStages::FRAGMENT, slot.in_fragment);
        layout.push(wgpu::BindGroupLayoutEntry { binding: slot.binding, visibility, ty, count: None });
        held.push((slot.binding, what));
    }
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &layout });
    let entries: Vec<_> = held
        .iter()
        .map(|(binding, what)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: match what {
                Held::Buffer(buffer) => buffer.as_entire_binding(),
                Held::View(view) => wgpu::BindingResource::TextureView(view),
                Held::Sampler(sampler) => wgpu::BindingResource::Sampler(sampler),
            },
        })
        .collect();
    let group =
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries: &entries });

    let module = |module: &naga::Module| {
        let source = wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module.clone()));
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source })
    };
    let (vertex, fragment) = (module(&translated.vertex), module(&translated.fragment));
    let attributes: Vec<_> = translated
        .attributes
        .iter()
        .map(|a| {
            assert_eq!((a.format.component, a.format.count), (Component::Float32, 2));
            let (offset, format) = (a.offset.into(), wgpu::VertexFormat::Float32x2);
            wgpu::VertexAttribute { offset, format, shader_location: a.location }
        })
        .collect();
    let buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: 8,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attributes,
    })];
    let format = wgpu::TextureFormat::Rgba32Float;
    let targets: Vec<_> = translated.outputs.iter().map(|_| Some(format.into())).collect();
    let front_face = if orientation.front_is_clockwise() { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw };
    let render = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        })),
        vertex: wgpu::VertexState {
            module: &vertex,
            entry_point: None,
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState { front_face, cull_mode: Some(wgpu::Face::Back), ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: None,
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    });

    let size = wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 };
    let images: Vec<_> = targets
        .iter()
        .map(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        })
        .collect();
    let views: Vec<_> = images.iter().map(|image| image.create_view(&Default::default())).collect();
    let attachments: Vec<_> = views
        .iter()
        .map(|view| {
            let ops = wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store };
            Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops })
        })
        .collect();
    let corners = buffer(&floats(corners.as_flattened()), wgpu::BufferUsages::VERTEX);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let desc = wgpu::RenderPassDescriptor { color_attachments: &attachments, ..Default::default() };
        let mut pass = encoder.begin_render_pass(&desc);
        pass.set_pipeline(&render);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, corners.slice(..));
        pass.draw(0..(corners.size() / 8) as u32, 0..1);
    }
    let row = WIDTH * 16;
    let copies: Vec<_> = images
        .iter()
        .map(|image| {
            let copy = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * HEIGHT),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
            encoder.copy_texture_to_buffer(
                image.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &copy, layout },
                size,
            );
            copy
        })
        .collect();
    queue.submit([encoder.finish()]);
    for copy in &copies {
        copy.map_async(wgpu::MapMode::Read, .., |result| result.expect("mapped"));
    }
    device.poll(wgpu::PollType::wait_indefinitely()).expect("drawn");
    if let Some(error) = pollster::block_on(errors.pop()) {
        panic!("{:?}: {error}", gpu.backend);
    }
    let pixels = |copy: &wgpu::Buffer| {
        let bytes = copy.get_mapped_range(..).expect("mapped").to_vec();
        let floats: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        floats.as_chunks::<4>().0.to_vec()
    };
    copies.iter().map(pixels).collect()
}

/// Pixel by pixel. `expected`: column, then row of the game (0 at the bottom of the image).
#[track_caller]
fn assert_image(what: &str, orientation: Orientation<'_>, found: &Pixels, expected: impl Fn(u32, u32) -> [f32; 4]) {
    for (i, found) in (0..).zip(found) {
        let (x, row) = (i % WIDTH, i / WIDTH);
        let y = if matches!(orientation, Orientation::Game) { row } else { HEIGHT - 1 - row };
        let expected = expected(x, y);
        let near = found.iter().zip(expected).all(|(a, b)| (a - b).abs() <= 1e-4 * b.abs().max(1.0));
        assert!(near, "{what}, {orientation:?}, column {x}, row {y}: {found:?} instead of {expected:?}");
    }
}

const TO_THE_CORNERS: &str = "#version 330
#extension GL_ARB_separate_shader_objects : require
in layout(location = 0) vec2 Pos;
out layout(location = 0) vec2 uv;
void main() { gl_Position = vec4(Pos, 0.25, 1) * 2.0; uv = Pos * 0.5 + 0.5; }
";

fn fills(head: &str, body: &str) -> String {
    format!(
        "#version 450\nin layout(location = 0) vec2 uv;\n\
         out layout(location = 0) vec4 o;\n{head}\nvoid main() {{ {body} }}\n"
    )
}

const POS: Data<'_> = &[("Pos", Component::Float32, 2)];

/// Whatever the order of the rows in the target, a program sees the position, the vertical derivative, the front faces
/// and the images of the game.
#[test]
fn the_target_is_seen_like_in_the_game() {
    let Some(judge) = translator("sense") else { return };
    let pipeline = pipeline(POS, &["TAtlas", "TDrawn"]);
    let size = [WIDTH as f32, HEIGHT as f32];
    for gpu in gpus() {
        for orientation in [Orientation::Screen { images: &["Drawn"] }, Orientation::Game] {
            let draw = |fragment: &str, corners: &[[f32; 2]]| {
                let sources = sources(TO_THE_CORNERS, fragment, &[]);
                let translated = one(&judge, &pipeline, &sources, orientation, gpu.dx12()).expect("translated");
                // Each texel has its own column and row, in the order of the game: from the bottom for an atlas, and for an
                // image drawn earlier, from the bottom of what it shows.
                let image = |turned: bool| {
                    let texel = |i: u32| {
                        let row = i / WIDTH;
                        [(i % WIDTH) as f32, if turned { HEIGHT - 1 - row } else { row } as f32, 7.0, 1.0]
                    };
                    Given::Image(WIDTH, (0..WIDTH * HEIGHT).map(texel).collect())
                };
                let turned = matches!(orientation, Orientation::Screen { .. });
                let given = [("Atlas", image(false)), ("Drawn", image(turned))];
                draw(&gpu, &pipeline, &translated, orientation, corners, &given).remove(0)
            };
            let what = |what: &str| format!("{:?}, {what}", gpu.backend);

            let program = fills("", "o = vec4(gl_FragCoord.xyz, 1.0 / gl_FragCoord.w);");
            let expected = |x: u32, y: u32| [x as f32 + 0.5, y as f32 + 0.5, 0.25, 2.0];
            assert_image(&what("position"), orientation, &draw(&program, &FRONT), expected);
            let program = fills("", "vec4 at = gl_FragCoord; at.x += gl_FragCoord[1]; o = vec4(at.x, uv, 0);");
            let expected = |x: u32, y: u32| {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                [x + y, x / size[0], y / size[1], 0.0]
            };
            assert_image(&what("position changed"), orientation, &draw(&program, &FRONT), expected);

            let body = "o = vec4(dFdx(uv.x), dFdy(uv.y), dFdyFine(uv.y), dFdyCoarse(uv.y)) * SIZE;";
            let head = "#define SIZE vec4(16, 6, 6, 6)";
            let program = fills(head, body);
            assert_image(&what("derivatives"), orientation, &draw(&program, &FRONT), |_, _| [1.0; 4]);

            let program = fills("", "o = vec4(gl_FrontFacing ? 5 : 3, 1, 1, 1);");
            assert_image(&what("front"), orientation, &draw(&program, &FRONT), |_, _| [5.0, 1.0, 1.0, 1.0]);
            let mut back = FRONT;
            back.reverse();
            assert_image(&what("back"), orientation, &draw(&program, &back), |_, _| [0.0, 0.0, 0.0, 1.0]);

            for (name, read) in [
                ("texture", "texture(IMAGE, uv)"),
                ("textureLod", "textureLod(IMAGE, uv, 0.0)"),
                ("texelFetch", "texelFetch(IMAGE, ivec2(gl_FragCoord.xy), 0)"),
            ] {
                for image in ["Atlas", "Drawn"] {
                    let head = format!("uniform sampler2D {image};");
                    let program = fills(&head, &format!("o = {};", read.replace("IMAGE", image)));
                    let expected = |x: u32, y: u32| [x as f32, y as f32, 7.0, 1.0];
                    let found = draw(&program, &FRONT);
                    assert_image(&what(&format!("{name} of {image}")), orientation, &found, expected);
                }
            }
        }
    }
}

/// Draws `fragment` with `TO_THE_CORNERS` in every direction and through every system: same values everywhere.
#[track_caller]
fn assert_constant(judge: &Judge, vertex: &str, fragment: &str, given: &[(&str, Given)], expected: &[[f32; 4]]) {
    let resources: Vec<String> = given
        .iter()
        .map(|(name, given)| match given {
            Given::Block(_) => format!("B{name}"),
            Given::Image(..) => format!("T{name}"),
            Given::Texels(_) => format!("X{name}"),
            Given::Wide(_) => format!("U{name}"),
        })
        .collect();
    let pipeline = pipeline(POS, &resources.iter().map(String::as_str).collect::<Vec<_>>());
    for gpu in gpus() {
        for orientation in [SCREEN, Orientation::Game] {
            let sources = sources(vertex, fragment, &[]);
            let translated = one(judge, &pipeline, &sources, orientation, gpu.dx12()).expect("translated");
            let images = draw(&gpu, &pipeline, &translated, orientation, &FRONT, given);
            assert_eq!(images.len(), expected.len());
            for (i, (image, expected)) in images.iter().zip(expected).enumerate() {
                assert_image(&format!("{:?}, target {i} of {fragment}", gpu.backend), orientation, image, |_, _| {
                    *expected
                });
            }
        }
    }
}

/// A buffer of texels, longer than a row of the image that replaces it, read from the two programs.
#[test]
fn a_buffer_of_texels_is_read_at_any_index() {
    let Some(judge) = translator("texels") else { return };
    let row = TEXELS_PER_ROW as i32;
    let texels: Vec<i32> = (0..row * 2 + 10).map(|i| i % 101 - 50).collect();
    let at = [3, row - 1, row, row * 2 + 9];
    let value = |i: i32| (i % 101 - 50) as f32;
    let vertex = format!(
        "#version 330\n#extension GL_ARB_separate_shader_objects : require\nin layout(location = 0) vec2 Pos;\n\
         out layout(location = 0) vec2 uv;\nuniform isamplerBuffer Texels;\nvoid main() {{\n\
         gl_Position = vec4(Pos, 0, 1); uv = vec2(texelFetch(Texels, {}).r, texelFetch(Texels, {} + gl_VertexIndex / 9).r); }}",
        at[0], at[1]
    );
    let fragment = fills(
        "uniform isamplerBuffer Texels;",
        &format!(
            "o = vec4(uv, texelFetch(Texels, {}).r, texelFetch(Texels, {} + int(gl_FragCoord.z)).r);",
            at[2], at[3]
        ),
    );
    assert_constant(&judge, &vertex, &fragment, &[("Texels", Given::Texels(texels))], &[at.map(value)]);
}

/// Whole texels of four numbers, read from the two programs: numbers that no float holds.
#[test]
fn a_buffer_of_wide_texels_is_read_as_it_is() {
    let Some(judge) = translator("wide") else { return };
    let texels: Vec<[u32; 4]> = (0..5000).map(|i| [i, 0xffff_0000 | i, 0x8000_0001, 7 * i]).collect();
    let vertex = "#version 330\n#extension GL_ARB_separate_shader_objects : require\nin layout(location = 0) vec2 Pos;\n\
         out layout(location = 0) vec2 uv;\nuniform usamplerBuffer Wide;\nvoid main() {\n\
         uvec4 at = texelFetch(Wide, 4999 + gl_VertexIndex / 9);\n\
         gl_Position = vec4(Pos, 0, 1); uv = vec2(at.y & 0xffffu, at.w); }";
    let fragment = fills(
        "uniform usamplerBuffer Wide;",
        "uvec4 at = texelFetch(Wide, 42 + int(gl_FragCoord.z)); o = vec4(uv, at.x, at.z == 0x80000001u ? 1 : 0);",
    );
    let expected = [4999.0, 34993.0, 42.0, 1.0];
    assert_constant(&judge, vertex, &fragment, &[("Wide", Given::Wide(texels))], &[expected]);
}

/// An attachment gives what the pass holds at the pixel of the fragment, whether the program asks for its place or not.
#[test]
fn an_attachment_is_read_at_the_pixel() {
    let Some(judge) = translator("attachment") else { return };
    let pipeline = pipeline(POS, &["IDrawn"]);
    let head = "layout(input_attachment_index = 2) uniform subpassInput Drawn;";
    for gpu in gpus() {
        for orientation in [SCREEN, Orientation::Game] {
            let turned = matches!(orientation, Orientation::Screen { .. });
            let texel = |i: u32| {
                let row = i / WIDTH;
                [(i % WIDTH) as f32, if turned { HEIGHT - 1 - row } else { row } as f32, 7.0, 1.0]
            };
            let given = [("Drawn", Given::Image(WIDTH, (0..WIDTH * HEIGHT).map(texel).collect()))];
            for (body, column) in [
                ("o = subpassLoad(Drawn);", 0.0),
                ("o = subpassLoad(Drawn) + vec4(floor(gl_FragCoord.xy), 0, 0);", 1.0),
            ] {
                let sources = sources(TO_THE_CORNERS, &fills(head, body), &[]);
                let translated = one(&judge, &pipeline, &sources, orientation, gpu.dx12()).expect("translated");
                let found = draw(&gpu, &pipeline, &translated, orientation, &FRONT, &given).remove(0);
                let expected = |x: u32, y: u32| [x as f32, y as f32].map(|at| at * (1.0 + column));
                assert_image(&format!("{:?}, {body}", gpu.backend), orientation, &found, |x, y| {
                    let [x, y] = expected(x, y);
                    [x, y, 7.0, 1.0]
                });
            }
        }
    }
}

/// Functions that naga lacks, in the plain words of `ADDITIONS`: values computed by the card.
#[test]
fn completed_functions_give_the_values_of_glsl() {
    let Some(judge) = translator("additions") else { return };
    // No rotation, no symmetry: a mistake of row, of column or of sign shows.
    let m = [2.0, -1.0, 0.5, 3.0, 1.0, 4.0, -2.0, 1.0, 0.0, 1.5, 3.0, -1.0, 5.0, 2.0, 1.0, 2.5];
    let block = || [("B", Given::Block(m.to_vec()))];
    let head = "layout(std140) uniform B { mat4 m; };
float away(mat4 a) { float d = 0; for (int c = 0; c < 4; c++) for (int r = 0; r < 4; r++) d = max(d, abs(a[c][r] - float(c == r))); return d; }";
    let same = "o = vec4(away(m * inverse(m)), away(mat4(mat3(m) * inverse(mat3(m)))), away(mat4(inverse(mat2(m)) * mat2(m))), 1);";
    assert_constant(&judge, TO_THE_CORNERS, &fills(head, same), &block(), &[[0.0, 0.0, 0.0, 1.0]]);
    // With the version of the game's own shaders, whose first lines stay first.
    let old = fills(head, "o = inverse(m) * vec4(m[0]);")
        .replace("#version 450", "#version 330\n#extension GL_ARB_separate_shader_objects : require");
    assert_constant(&judge, TO_THE_CORNERS, &old, &block(), &[[1.0, 0.0, 0.0, 0.0]]);
    // Its own function by this name stays its own.
    let own =
        fills("vec4 inverse(vec4 v) { return v.wzyx; }\nlayout(std140) uniform B { mat4 m; };", "o = inverse(m[1]);");
    assert_constant(&judge, TO_THE_CORNERS, &own, &block(), &[[1.0, -2.0, 4.0, 1.0]]);

    let outer = fills(
        head,
        "mat3 a = outerProduct(m[0].xyz, m[1].xyz); mat2 b = outerProduct(m[0].xy, m[1].xy);
        o = vec4(a[2][0], a[0][2], b[1][0], outerProduct(m[0], m[1])[3][1]);",
    );
    assert_constant(&judge, TO_THE_CORNERS, &outer, &block(), &[[-4.0, 0.5, 8.0, -1.0]]);
    let parts = fills(head, "vec2 whole; vec2 rest = modf(m[3].wy * vec2(1, -1.25), whole); o = vec4(whole, rest);");
    assert_constant(&judge, TO_THE_CORNERS, &parts, &block(), &[[2.0, -2.0, 0.5, -0.5]]);
    let powers = fills(
        head,
        "ivec3 e; vec3 f = frexp(vec3(m[3].x, -m[0].z, m[2].x), e); int n; float g = frexp(m[1].y, n);
        o = vec4(f.x + e.x * 10, f.y + e.y * 10, f.z + e.z + g + n * 10, ldexp(m[2].y, int(m[0].w)));",
    );
    // 5 = 0.625 * 2^3; -0.5 = -0.5 * 2^0; 0 = 0 * 2^0; 4 = 0.5 * 2^3; 1.5 * 2^3.
    assert_constant(&judge, TO_THE_CORNERS, &powers, &block(), &[[30.625, -0.5, 30.5, 12.0]]);
}

/// What passes from one program to the other and to the targets: arrays, matrices, interpolation chosen by the
/// fragment program alone, outputs of fewer than four components, two targets, an early return.
#[test]
fn interfaces_that_naga_does_not_have() {
    let Some(judge) = translator("interfaces") else { return };
    let vertex = |outputs: &str, body: &str| {
        format!(
            "#version 450\nin layout(location = 0) vec2 Pos;\nout layout(location = 0) vec2 uv;\n{outputs}\n\
             void main() {{ gl_Position = vec4(Pos, 0, 1); uv = Pos; {body} }}\n"
        )
    };
    let v = vertex(
        "layout(location = 1) out vec3 a[2][2]; layout(location = 5) out mat3 m; layout(location = 9) flat out int n[2];",
        "for (int i = 0; i < 4; i++) a[i / 2][i % 2] = vec3(i, 1, 2); m = mat3(5, 6, 7, 8, 9, 10, 11, 12, 13); n[0] = 3; n[1] = 4;",
    );
    let f = fills(
        "layout(location = 1) in vec3 a[2][2]; layout(location = 5) in mat3 m; layout(location = 9) flat in int n[2];",
        "o = vec4(a[1][0].x, a[int(uv.x * 0.1)][1].x, m[1][2], m[2][0] + n[0] * 100 + n[1] * 1000);",
    );
    assert_constant(&judge, &v, &f, &[], &[[2.0, 1.0, 10.0, 4311.0]]);

    // Written for nobody, whole numbers included.
    let v = vertex(
        "layout(location = 1) flat out ivec2 a[2]; layout(location = 3) out vec3 b;",
        "a[0] = a[1] = ivec2(1); b = vec3(1);",
    );
    assert_constant(&judge, &v, &fills("", "o = vec4(1, 2, 3, 4);"), &[], &[[1.0, 2.0, 3.0, 4.0]]);
    let v = vertex("layout(location = 1) flat out int a;", "a = 1;");
    assert_constant(&judge, &v, &fills("", "o = vec4(1, 2, 3, 4);"), &[], &[[1.0, 2.0, 3.0, 4.0]]);

    // Vulkan only looks at the fragment program: here `noperspective`, that the vertex program does not say.
    let v =
        vertex("layout(location = 1) out float a; layout(location = 2) noperspective out float b;", "a = 3; b = 4;");
    let f = fills(
        "layout(location = 1) noperspective in float a; layout(location = 2) in float b;",
        "o = vec4(a, b, 0, 1);",
    );
    assert_constant(&judge, &v, &f, &[], &[[3.0, 4.0, 0.0, 1.0]]);

    let f = "#version 450\nlayout(location = 0) out vec3 o; layout(location = 1) out float p[2];\n\
             void main() { o = vec3(1, 2, 3); p[0] = 4; p[1] = 5; if (gl_FragCoord.x < 100) return; o.x = 9; }";
    assert_constant(
        &judge,
        TO_THE_CORNERS,
        f,
        &[],
        &[[1.0, 2.0, 3.0, 1.0], [4.0, 0.0, 0.0, 1.0], [5.0, 0.0, 0.0, 1.0]],
    );
}

/// The output of the compiler is used again as long as nothing of the program changes, and only if it is intact.
#[test]
fn the_compiler_is_asked_once() {
    let Some(judge) = translator("cache") else { return };
    let files = || {
        let mut files: Vec<_> =
            std::fs::read_dir(&judge.cache).into_iter().flatten().map(|f| f.expect("file").path()).collect();
        files.sort();
        files
    };
    let fragment = |body: &str| fills("#include <a.glsl>\n#if 0\n#include <missing.glsl>\n#endif", body);
    let includes = [("minecraft:a.glsl", "#include <mine:b.glsl>\n"), ("mine:b.glsl", "#define ONE 1\n")];
    let mut pipeline = pipeline(POS, &[]);
    let run = |pipeline: &Pipeline, body: &str, includes: &[(&str, &str)]| {
        let sources = sources(TO_THE_CORNERS, &fragment(body), includes);
        one(&judge, pipeline, &sources, SCREEN, false).map(|t| format!("{:?}{:?}", t.vertex, t.fragment))
    };
    let first = run(&pipeline, "o = vec4(ONE);", &includes).expect("translated");
    let kept = files();
    assert_eq!(kept.len(), 2);

    // With the content of the other program under the name of the first, the answer changes: the files are read.
    let content: Vec<Vec<u8>> = kept.iter().map(|file| std::fs::read(file).expect("content")).collect();
    assert_eq!(run(&pipeline, "o = vec4(ONE);", &includes), Ok(first.clone()));
    std::fs::write(&kept[0], &content[1]).expect("write");
    assert_ne!(run(&pipeline, "o = vec4(ONE);", &includes), Ok(first.clone()), "the file is not read");
    // Damaged, cut, empty: compiled again, and written again.
    for damaged in [[&content[0][..50], b"!", &content[0][51..]].concat(), content[0][..100].to_vec(), Vec::new()] {
        std::fs::write(&kept[0], damaged).expect("write");
        assert_eq!(run(&pipeline, "o = vec4(ONE);", &includes), Ok(first.clone()));
        assert_eq!(std::fs::read(&kept[0]).expect("content"), content[0]);
    }

    // Text, text of an include of an include, constants: one more program each time.
    run(&pipeline, "o = vec4(ONE + 1);", &includes).expect("translated");
    assert_eq!(files().len(), 3);
    run(&pipeline, "o = vec4(ONE);", &[includes[0], ("mine:b.glsl", "#define ONE 2\n")]).expect("translated");
    assert_eq!(files().len(), 4);
    pipeline.defines.push(("UNUSED".into(), None));
    run(&pipeline, "o = vec4(ONE);", &includes).expect("translated");
    assert_eq!(files().len(), 6);
    // A mistake leaves nothing.
    assert!(run(&pipeline, "mistake", &includes).is_err());
    assert_eq!(files().len(), 6);

    // Too large: the oldest go.
    for (i, file) in (0..).zip(files()) {
        std::fs::write(&file, [0; 100]).expect("write");
        let date = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 * (10 - i));
        std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(date)).expect("date");
    }
    let before = files();
    cache::trim_to(&judge.cache, 600, 100);
    assert_eq!(files(), before);
    cache::trim_to(&judge.cache, 599, 250);
    assert_eq!(files(), before[..2]);
}
