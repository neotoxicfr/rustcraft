//! Families of drawings taken over by the shaders of packs: the bytes and the numbers that the programs of the game
//! read, whole families only, then drawings by the card, on Vulkan and on DX12, compared pixel by pixel.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::Mat4;
use rc_data::Install;
use rc_data::shader_table::{Pipeline, ShaderTable, Topology};
use rc_pack_shaders::Sources;
use rc_testdata::{VERSION, need};

use super::draws::{Draws, Layer, Sampling, Texture, Vertices};
use super::pipelines::{DRAWN, Family, FamilyPipelines, PackPipeline, PackShaders, family, is_stage, left_out, whole};
use super::tests::{installed, over, witness_pack, write};
use super::tests_ecarts_sh13::{cards, cards_within};
use super::uniforms::{Block, FrameValues, Transforms};
use super::vertices::{Layout, Order, Vertex};
use super::*;
use crate::render::upload::Uploader;

/// Bytes with these values at these places, zeros elsewhere.
fn laid_out(size: usize, values: &[(usize, f32)], integers: &[(usize, i32)]) -> Vec<u8> {
    let mut bytes = vec![0; size];
    for (at, value) in values {
        bytes[*at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (at, value) in integers {
        bytes[*at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// `values` one after the other from `at`.
fn numbers(at: usize, values: &[f32]) -> Vec<(usize, f32)> {
    values.iter().enumerate().map(|(i, value)| (at + i * 4, *value)).collect()
}

/// Its element of row r and column c is `base` + 10 r + c.
fn matrix(base: f32) -> Mat4 {
    Mat4::from_cols_array(&std::array::from_fn(|i| base + (i % 4) as f32 * 10.0 + (i / 4) as f32))
}

/// Places written by hand: a vector of three takes the place of four, but a number that follows it fills the hole.
#[test]
fn blocks_have_the_bytes_of_the_game() {
    // A matrix goes column after column.
    let column_by_column = |at: usize, base: f32| {
        let of = [0.0, 10.0, 20.0, 30.0, 1.0, 11.0, 21.0, 31.0, 2.0, 12.0, 22.0, 32.0, 3.0, 13.0, 23.0, 33.0];
        numbers(at, &of.map(|v| v + base))
    };
    let check = |block: Block<'_>, name: &str, expected: Vec<u8>| {
        assert_eq!(block.name(), name);
        assert_eq!(block.bytes(), expected, "{name}");
    };

    check(Block::Projection(matrix(0.0)), "Projection", laid_out(64, &column_by_column(0, 0.0), &[]));
    let values = Transforms {
        model_view: matrix(100.0),
        texture: matrix(200.0),
        color: [0.1, 0.2, 0.3, 0.4],
        offset: [5.0, 6.0, 7.0],
    };
    let rest = numbers(128, &[0.1, 0.2, 0.3, 0.4, 5.0, 6.0, 7.0]);
    let expected = [column_by_column(0, 100.0), column_by_column(64, 200.0), rest].concat();
    check(Block::Transforms(values), "DynamicTransforms", laid_out(156, &expected, &[]));
    let still = [0, 20, 40, 60, 64, 84, 104, 124, 128, 132, 136, 140].map(|at| (at, 1.0));
    check(Block::Transforms(Transforms::default()), "DynamicTransforms", laid_out(156, &still, &[]));

    let fog = rc_env::Fog {
        color: [0.1, 0.2, 0.3, 0.0],
        env_start: 1.0,
        env_end: 2.0,
        render_start: 3.0,
        render_end: 4.0,
        sky_end: 5.0,
        cloud_end: 6.0,
    };
    let expected = numbers(0, &[0.1, 0.2, 0.3, 1.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    check(Block::Fog(Some(&fog)), "Fog", laid_out(40, &expected, &[]));
    check(Block::Fog(None), "Fog", laid_out(40, &numbers(16, &[f32::MAX; 6]), &[]));
    let lights = [[0.1, 0.2, 0.3], [0.4, 0.5, 0.6]];
    let expected = [numbers(0, &lights[0]), numbers(16, &lights[1])].concat();
    check(Block::Lights(lights), "Lighting", laid_out(28, &expected, &[]));

    let terrain = Block::Terrain { model_view: matrix(0.0), atlas: [1024, 512] };
    let expected = laid_out(72, &column_by_column(0, 0.0), &[(64, 1024), (68, 512)]);
    check(terrain, "TerrainUniform", expected);
    let section = Block::Section { origin: [-16, 64, 32], visibility: 0.75 };
    check(section, "ChunkSection", laid_out(16, &[(12, 0.75)], &[(0, -16), (4, 64), (8, 32)]));
    let clouds = Block::Clouds { color: [1.0, 0.9, 0.8, 0.7], offset: [-3.0, 60.0, -5.0] };
    let expected = [numbers(0, &[1.0, 0.9, 0.8, 0.7, -3.0, 60.0, -5.0]), numbers(32, &[12.0, 4.0, 12.0])].concat();
    check(clouds, "CloudInfo", laid_out(44, &expected, &[]));
    let light = rc_env::LightmapInput {
        sky_factor: 0.1,
        block_factor: 0.2,
        night_vision: 0.3,
        darkness: 0.4,
        boss_darken: 0.5,
        brightness: 0.6,
        block_tint: [1.0, 2.0, 3.0, 9.0],
        sky_color: [4.0, 5.0, 6.0, 9.0],
        ambient: [7.0, 8.0, 9.0, 9.0],
        night_vision_color: [10.0, 11.0, 12.0, 9.0],
    };
    let expected = [
        numbers(0, &[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]),
        numbers(32, &[1.0, 2.0, 3.0]),
        numbers(48, &[4.0, 5.0, 6.0]),
        numbers(64, &[7.0, 8.0, 9.0]),
        numbers(80, &[10.0, 11.0, 12.0]),
    ];
    check(Block::Lightmap(&light), "LightmapInfo", laid_out(92, &expected.concat(), &[]));
    check(Block::TargetHeight(720), "", laid_out(4, &[(0, 720.0)], &[]));

    let values = FrameValues {
        camera: [-0.25, 64.5, 100.0],
        glint_strength: 0.75,
        game_time: 24000 * 3 + 6000,
        size: (1920, 1080),
        menu_blur: 5,
        rgss: true,
        lights,
        ..Default::default()
    };
    let expected = [(12, 0.75), (16, -0.75), (20, -0.5), (28, 0.25), (32, 1920.0), (36, 1080.0)];
    let integers = [(0, -1), (4, 64), (8, 100), (40, 5), (44, 1)];
    check(Block::Globals(&values), "Globals", laid_out(48, &expected, &integers));
}

fn table() -> Option<ShaderTable> {
    need(rc_data::shader_table(VERSION).ok(), "pipelines of the installed game")
}

fn short(pipeline: &Pipeline) -> &str {
    pipeline.name.strip_prefix("minecraft:pipeline/").expect("name of the game")
}

fn named<'a>(table: &'a ShaderTable, name: &str) -> &'a Pipeline {
    table.pipelines.iter().find(|p| short(p) == name).unwrap_or_else(|| panic!("no {name}"))
}

/// A vertex whose elements can all be told from each other, in every format of the game.
#[test]
fn vertices_have_the_bytes_of_the_game() {
    let Some(table) = table() else { return };
    let vertex = Vertex {
        position: [1.0, 2.0, -3.0],
        color: [10, 20, 30, 40],
        uv: [0.25, 0.5],
        overlay: [3, 10],
        light: [240, 16],
        glint_uv: [0.125, 2.0],
        normal: [1.0, -0.5, -7.0],
        line_width: 2.5,
    };
    let floats = |values: &[f32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let position = floats(&[1.0, 2.0, -3.0]);
    let color = vec![10, 20, 30, 40];
    let (uv, glint) = (floats(&[0.25, 0.5]), floats(&[0.125, 2.0]));
    let (overlay, light) = (vec![3, 0, 10, 0], vec![240, 0, 16, 0]);
    // 63.5 is cut to 63, -7 stops at -1, and nothing is written in the fourth byte.
    let normal = vec![127, 193, 129, 0];
    let width = floats(&[2.5]);
    let cases: [(&str, u32, &[&Vec<u8>]); 13] = [
        ("panorama", 12, &[&position]),
        ("gui", 16, &[&position, &color]),
        ("celestial", 20, &[&position, &uv]),
        ("debug_points", 20, &[&position, &color, &width]),
        ("leash", 20, &[&position, &color, &light]),
        ("gui_textured", 24, &[&position, &uv, &color]),
        ("gui_text", 24, &[&position, &uv, &color]),
        ("lines", 24, &[&position, &color, &normal, &width]),
        ("solid_terrain", 28, &[&position, &color, &uv, &light]),
        ("weather", 28, &[&position, &uv, &color, &light]),
        ("text", 28, &[&position, &uv, &light, &color]),
        ("entity_solid", 36, &[&position, &color, &uv, &overlay, &light, &normal]),
        ("item_cutout", 44, &[&position, &color, &uv, &overlay, &light, &glint, &normal]),
    ];
    let mut seen = Vec::new();
    for (name, size, parts) in cases {
        let layout = Layout::of(named(&table, name)).expect("known format");
        assert_eq!(layout.stride, size, "{name}");
        let mut bytes = vec![7; 3];
        layout.write(&mut bytes, &vertex);
        layout.write(&mut bytes, &vertex);
        let one: Vec<u8> = parts.iter().flat_map(|part| part.iter().copied()).collect();
        assert_eq!(bytes, [&[7; 3], one.as_slice(), &one].concat(), "{name}");
        seen.push(layout);
    }
    // Nothing left out: every pipeline has one of these formats, or no vertices.
    for pipeline in &table.pipelines {
        let layout = Layout::of(pipeline).unwrap_or_else(|why| panic!("{}: {why}", pipeline.name));
        assert!(layout.stride == 0 || seen.contains(&layout), "{}: {layout:?}", pipeline.name);
    }
    let mut strange = named(&table, "gui").clone();
    strange.vertex_buffers[0].attributes[1].name = "Colour".into();
    assert!(Layout::of(&strange).is_err());
}

#[test]
fn indices_follow_the_order_of_the_game() {
    let check = |topology, vertices, expected: &[u32]| {
        let order = Order::of(topology).1;
        assert_eq!(order.indices(vertices), expected, "{topology:?}");
        assert_eq!(order.count(vertices) as usize, expected.len(), "{topology:?}");
    };
    check(Topology::Quads, 8, &[0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4]);
    check(Topology::Lines, 8, &[0, 1, 2, 3, 2, 1, 4, 5, 6, 7, 6, 5]);
    // A face that is not whole is not drawn.
    check(Topology::Quads, 7, &[0, 1, 2, 2, 3, 0]);
    check(Topology::TriangleFan, 5, &[1, 2, 0, 2, 3, 0, 3, 4, 0]);
    check(Topology::TriangleFan, 2, &[]);
    check(Topology::TriangleFan, 0, &[]);
    check(Topology::Triangles, 3, &[0, 1, 2]);
    check(Topology::TriangleStrip, 4, &[0, 1, 2, 3]);
}

/// Classic pipelines of each family, then those of the improved transparency.
const COUNTS: [(Family, (usize, usize)); 21] = [
    (Family::Interface, (10, 0)),
    (Family::InterfaceText, (2, 0)),
    (Family::ScreenEffects, (2, 0)),
    (Family::Panorama, (1, 0)),
    (Family::Sky, (5, 0)),
    (Family::Clouds, (2, 6)),
    (Family::Weather, (1, 3)),
    (Family::WorldBorder, (1, 3)),
    (Family::Lines, (5, 3)),
    (Family::Debug, (4, 12)),
    (Family::Lightning, (2, 6)),
    (Family::Leash, (1, 0)),
    (Family::Beams, (2, 3)),
    (Family::Portals, (2, 0)),
    (Family::Cracks, (1, 3)),
    (Family::Particles, (2, 3)),
    (Family::WorldText, (6, 12)),
    (Family::Entities, (25, 21)),
    (Family::Items, (6, 12)),
    (Family::Terrain, (8, 8)),
    (Family::Light, (1, 0)),
];

fn all_families() -> Vec<Family> {
    COUNTS.map(|(family, _)| family).to_vec()
}

/// Every pipeline of the game is in the family it is drawn with, except the passes over a whole image.
#[test]
fn every_pipeline_has_its_family() {
    let Some(table) = table() else { return };
    let mut families: BTreeMap<Option<Family>, Vec<&str>> = BTreeMap::new();
    for pipeline in &table.pipelines {
        families.entry(family(pipeline)).or_default().push(short(pipeline));
    }
    let names = |family: Option<Family>| families[&family].join(" ");
    assert_eq!(
        names(None),
        "animate_sprite_blit animate_sprite_interpolate blit_depth blit_depth_bounds blit_depth_during_depth_bounds \
         entity_outline_blit integrate_depth tracy_blit"
    );
    assert_eq!(
        names(Some(Family::Interface)),
        "crosshair gui gui_invert gui_nausea_overlay gui_opaque_textured_background gui_text_highlight \
         gui_textured gui_textured_premultiplied_alpha mojang_logo vignette"
    );
    assert_eq!(names(Some(Family::InterfaceText)), "gui_text gui_text_grayscale");
    assert_eq!(names(Some(Family::Sky)), "celestial end_sky sky stars sunrise_sunset");
    assert_eq!(names(Some(Family::ScreenEffects)), "block_screen_effect fire_screen_effect");
    assert_eq!(
        names(Some(Family::Weather)),
        "oit_accumulate_weather oit_depth_bounds_weather oit_transmittance_weather weather"
    );
    let count = |(family, names): (&Option<Family>, &Vec<&str>)| {
        let improved = names.iter().filter(|name| name.starts_with("oit_") && **name != "oit_water_mask").count();
        Some(((*family)?, (names.len() - improved, improved)))
    };
    assert_eq!(families.iter().filter_map(count).collect::<BTreeMap<_, _>>(), BTreeMap::from(COUNTS));
}

/// The warning says that a program is drawn when all its families are, wherever the game draws them: the lists are written
/// by hand.
#[test]
fn the_warning_knows_the_families_that_are_drawn() {
    let Some(table) = table() else { return };
    let mut programs: BTreeMap<&str, Vec<Option<Family>>> = BTreeMap::new();
    for pipeline in &table.pipelines {
        for program in [&pipeline.vertex, &pipeline.fragment] {
            programs.entry(program.strip_prefix("minecraft:core/").expect("core")).or_default().push(family(pipeline));
        }
    }
    for (name, families) in programs {
        let Some(families) = families.into_iter().collect::<Option<Vec<_>>>() else { continue };
        let drawn = families.iter().all(|family| DRAWN.contains(family));
        let everywhere = drawn && !warning::PARTLY_DRAWN.contains(&name);
        assert_eq!(warning::is_drawn(name), everywhere, "{name}: {families:?}");
    }
}

/// Two programs that work together are both the pack's or both the game's, in all their pipelines; a family that even the
/// game's programs do not draw is left to ours.
#[test]
fn a_family_is_whole_or_not_there() {
    let pipeline = |name: &str, vertex: &str, fragment: &str, required| Pipeline {
        name: format!("minecraft:pipeline/{name}"),
        required,
        vertex: vertex.into(),
        fragment: fragment.into(),
        defines: Vec::new(),
        resources: Vec::new(),
        vertex_buffers: Vec::new(),
        targets: Vec::new(),
        depth: None,
        cull: false,
        wireframe: false,
        topology: Topology::Quads,
        push_constants: 0,
    };
    let list = [
        pipeline("a", "v", "f", true),
        pipeline("b", "v", "f", true),
        pipeline("c", "v", "g", true),
        pipeline("d", "w", "g", false),
    ];
    let list: Vec<&Pipeline> = list.iter().collect();
    let game = Sources { includes: BTreeMap::from([("game".into(), String::new())]), ..Default::default() };
    // `spoiled`: what fails from the packs, then from the game. Gives where each comes from, the programs left out, and
    // whether the game was read.
    let run = |packs: &[&str], game_too: &[&str]| {
        let spoiled = [packs, game_too];
        let make = |pipelines: &[&Pipeline], sources: &Sources| {
            let rank = usize::from(!sources.includes.is_empty());
            let one = |p: &&Pipeline| {
                if spoiled[rank].contains(&short(p)) { Err("spoiled".to_owned()) } else { Ok(["pack", "game"][rank]) }
            };
            pipelines.iter().map(one).collect()
        };
        let mut read = false;
        let from_the_game = || {
            read = true;
            &game
        };
        let made = whole(&list, &Sources::default(), from_the_game, make).map(|(made, fallen)| {
            let made: Vec<String> = made.into_iter().map(|(name, from)| format!("{name}:{from}")).collect();
            (made.join(" "), fallen.into_iter().collect::<Vec<_>>().join(" "))
        });
        (made, read)
    };
    let all = |made: &str, fallen: &str| Ok((made.to_owned(), fallen.to_owned()));
    assert_eq!(run(&[], &["a", "b", "c", "d"]), (all("a:pack b:pack c:pack d:pack", ""), false));
    assert_eq!(run(&["b"], &[]), (all("a:game b:game c:pack d:pack", "f v"), true));
    assert_eq!(run(&["a", "c"], &[]), (all("a:game b:game c:game d:pack", "f g v"), true));
    // The game does without an optional one.
    assert_eq!(run(&["d"], &["d"]), (all("a:pack b:pack c:pack", ""), false));
    assert_eq!(run(&["c"], &["c"]), (Err("minecraft:pipeline/c: spoiled".into()), true));
}

/// Shaders of `pack`, that the game accepts.
pub(crate) fn accepted_pack(install: &Install, pack: &Path) -> Arc<PackShaderSources> {
    let judge = |replaced: &_| verdict_of_the_game(install, replaced);
    let (shaders, ()) = judged_beside(&over(install, pack), judge, || Some(())).expect("accepted");
    shaders.expect("shaders of the pack")
}

/// A pack of these files of `shaders/core/`.
pub(super) fn pack(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-families-{test}")));
    for (name, text) in files {
        write(&pack, &[(format!("assets/minecraft/shaders/core/{name}").as_str(), *text)]);
    }
    pack
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A pack that touches nothing of what is drawn this way leaves nothing on the card; neither does one that could not be
/// judged.
#[test]
fn nothing_is_made_for_what_the_packs_do_not_touch() {
    let Some(install) = installed() else { return };
    let light = "#version 330\n#extension GL_ARB_separate_shader_objects : require\n\
                 layout(location = 0) out vec4 o;\nvoid main() { o = vec4(1); }\n";
    let shaders = accepted_pack(&install, &pack("light", &[("lightmap.fsh", light)]));
    let all = all_families();
    let others: Vec<Family> = all.iter().copied().filter(|family| *family != Family::Light).collect();
    assert!(left_out(&shaders.replaced, &all).is_empty());
    let unjudged = PackShaderSources {
        replaced: shaders.replaced.clone(),
        unjudged: Some(Unjudged::NoCompiler),
        left_out: BTreeSet::new(),
    };
    for (_, device, _) in cards() {
        let made = |shaders: &_, drawn: &[Family]| {
            let made = PackShaders::new(&device, shaders, FORMAT, drawn);
            assert_eq!(made.1, BTreeSet::new());
            made.0.map(|packs| {
                assert!(!packs.draw_the_world());
                packs.families.into_keys().collect::<Vec<_>>()
            })
        };
        assert_eq!(made(&shaders, &[]), None);
        assert_eq!(made(&shaders, &others), None);
        assert_eq!(made(&shaders, &all), Some(vec![Family::Light]));
        assert_eq!(made(&unjudged, &all), None);
    }
}

/// The witness pack replaces every program: every pipeline of every family is made by the card, on both systems.
#[test]
fn every_pipeline_of_the_game_is_made() {
    let (Some(install), Some(table)) = (installed(), table()) else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "families"));
    let all = all_families();
    assert!(left_out(&shaders.replaced, &all).is_empty());
    for (backend, device, _) in cards() {
        let started = Instant::now();
        let (packs, left_out) = PackShaders::new(&device, &shaders, FORMAT, &all);
        let packs = packs.expect("families");
        assert_eq!(left_out, BTreeSet::new(), "{backend:?}");
        assert!(packs.draw_the_world());
        let made: usize = packs.families.values().map(BTreeMap::len).sum();
        eprintln!("{backend:?}: {made} pipelines in {} ms", started.elapsed().as_millis());
        let missing = |p: &&Pipeline| {
            family(p).is_some_and(|family| !packs.family(family).is_some_and(|made| made.contains_key(short(p))))
        };
        let missing: Vec<&str> = table.pipelines.iter().filter(missing).map(short).collect();
        if device.features().contains(wgpu::Features::POLYGON_MODE_LINE | wgpu::Features::FLOAT32_BLENDABLE) {
            assert_eq!((made, missing), (187, vec![]), "{backend:?}");
        }
    }
}

const SIDE: u32 = 16;

/// An image of [`SIDE`] pixels, transparent at first, in which `packs` draws.
struct Canvas<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    up: Uploader,
    packs: PackShaders,
    left_out: BTreeSet<String>,
}

/// Pipelines to draw with.
struct Pencils<'a>(&'a BTreeMap<Family, FamilyPipelines>);

impl Pencils<'_> {
    fn get(&self, family: Family, name: &str) -> &Arc<PackPipeline> {
        self.0[&family].get(name).unwrap_or_else(|| panic!("no {name}"))
    }
}

impl<'a> Canvas<'a> {
    fn new(
        device: &'a wgpu::Device,
        queue: &'a wgpu::Queue,
        shaders: &PackShaderSources,
        drawn: &[Family],
    ) -> Canvas<'a> {
        let (packs, left_out) = PackShaders::new(device, shaders, FORMAT, drawn);
        Canvas { device, queue, up: Uploader::new(device, true), packs: packs.expect("families"), left_out }
    }

    fn texture(&self, side: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    /// A square image of these colours.
    fn image(&self, texels: &[[u8; 4]]) -> wgpu::TextureView {
        let side = texels.len().isqrt() as u32;
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let image = self.texture(side, FORMAT, usage);
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: None };
        self.queue.write_texture(image.as_image_copy(), texels.as_flattened(), layout, image.size());
        image.create_view(&Default::default())
    }

    /// Records with `record`, one unit for a pixel and `y` going down; then shows the lists in this order.
    fn show(&mut self, lists: &[(Family, Layer)], record: impl FnOnce(&Pencils<'_>, &mut Draws)) -> Vec<[u8; 4]> {
        let PackShaders { families, draws, .. } = &mut self.packs;
        draws.begin(&FrameValues { size: (SIDE, SIDE), ..Default::default() });
        draws.set(Block::Projection(one_unit_a_pixel(1.0)));
        draws.set(Block::Transforms(Transforms::default()));
        draws.set(Block::Fog(None));
        record(&Pencils(families), draws);
        draws.upload(self.queue, &mut self.up);

        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let color = self.texture(SIDE, FORMAT, drawn | wgpu::TextureUsages::COPY_SRC);
        let depth = self.texture(SIDE, wgpu::TextureFormat::Depth32Float, drawn);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: clear, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth.create_view(&Default::default()),
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            for (family, layer) in lists {
                self.packs.draws.replay(*family, *layer, &mut pass);
            }
        }
        let row = (SIDE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let copy = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * SIDE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
        let to = wgpu::TexelCopyBufferInfo { buffer: &copy, layout };
        encoder.copy_texture_to_buffer(color.as_image_copy(), to, color.size());
        self.up.submit(self.queue, encoder.finish());
        copy.map_async(wgpu::MapMode::Read, .., |result| result.expect("mapped"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("drawn");
        let bytes = copy.get_mapped_range(..).expect("mapped").to_vec();
        bytes.chunks_exact(row as usize).flat_map(|r| r[..SIDE as usize * 4].as_chunks().0.to_vec()).collect()
    }
}

/// `y` goes down, and the depth grows towards the eye, up to `depth`.
fn one_unit_a_pixel(depth: f32) -> Mat4 {
    let (side, half) = (2.0 / SIDE as f32, 0.5 / depth);
    Mat4::from_cols_array(&[
        side, 0.0, 0.0, 0.0, //
        0.0, -side, 0.0, 0.0, //
        0.0, 0.0, half, 0.0, //
        -1.0, 1.0, 0.5, 1.0, //
    ])
}

/// Corners of a face in the order of the game: top left, then down, right and up again.
fn face([left, top, right, bottom]: [f32; 4], z: f32, color: [u8; 4]) -> [Vertex; 4] {
    [(left, top, [0.0, 0.0]), (left, bottom, [0.0, 1.0]), (right, bottom, [1.0, 1.0]), (right, top, [1.0, 0.0])]
        .map(|(x, y, uv)| Vertex { position: [x, y, z], color, uv, ..Default::default() })
}

#[track_caller]
fn assert_image(what: &str, found: &[[u8; 4]], expected: impl Fn(u32, u32) -> [u8; 4]) {
    for (i, found) in (0..).zip(found) {
        let (x, y) = (i % SIDE, i / SIDE);
        let expected = expected(x, y);
        let near = found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "{what}, column {x}, row {y}: {found:?} instead of {expected:?}");
    }
}

const NOTHING: [u8; 4] = [0; 4];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255; 4];

/// The programs of the game, through the way of the packs: places, order, transformations, limits, blend, images, traces,
/// fans and depth, the images written by hand.
#[test]
fn the_card_draws_what_was_recorded() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "drawn"));
    let here = (Family::Interface, Layer::Front);
    for (backend, device, queue) in cards() {
        let what = |what: &str| format!("{backend:?}, {what}");
        let drawn = [Family::Interface, Family::Lines, Family::Debug];
        let mut canvas = Canvas::new(&device, &queue, &shaders, &drawn);

        // Order, limits, transformation and tint; the way back to no limits; a face seen from behind.
        let found = canvas.show(&[here], |pencils, draws| {
            let gui = pencils.get(Family::Interface, "gui");
            let push = |draws: &mut Draws, scissor, place, color| {
                draws.push(here, gui, &[], scissor, Vertices::Interface(&face(place, 0.0, color)));
            };
            let whole = [0.0, 0.0, 16.0, 16.0];
            push(draws, None, [0.0, 0.0, 8.0, 4.0], RED);
            push(draws, Some([2, 1, 3, 2]), whole, WHITE);
            push(draws, Some([14, 14, 9, 9]), whole, WHITE);
            push(draws, Some([20, 0, 4, 4]), whole, WHITE);
            draws.set(Block::Transforms(Transforms {
                model_view: Mat4::from_translation(glam::vec3(8.0, 8.0, 0.0)),
                color: [0.0, 1.0, 1.0, 0.5],
                ..Default::default()
            }));
            push(draws, None, [0.0, 0.0, 4.0, 4.0], WHITE);
            draws.set(Block::Transforms(Transforms::default()));
            push(draws, None, [0.0, 12.0, 4.0, 16.0], BLUE);
            let mut behind = face([8.0, 0.0, 16.0, 4.0], 0.0, WHITE);
            behind.reverse();
            draws.push(here, gui, &[], None, Vertices::Interface(&behind));
        });
        assert_image(&what("faces"), &found, |x, y| match (x, y) {
            (2..5, 1..3) | (14.., 14..) => WHITE,
            (0..8, 0..4) => RED,
            // Half of its colour over nothing, and its own opacity.
            (8..12, 8..12) => [0, 128, 128, 128],
            (0..4, 12..) => BLUE,
            _ => NOTHING,
        });

        // An image of two texels a side, exact then repeated; stripes blended when enlarged, then when reduced.
        let view = canvas.image(&[RED, GREEN, BLUE, WHITE]);
        let stripes = canvas.image(&[[RED, GREEN]; 8].concat());
        for frame in ["first frame", "second frame"] {
            let found = canvas.show(&[here], |pencils, draws| {
                let textured = pencils.get(Family::Interface, "gui_textured");
                let texture = |sampling| [Texture { name: "Sampler0", view: &view, sampling }];
                let half = face([0.0, 0.0, 8.0, 8.0], 0.0, WHITE);
                let twice = face([8.0, 8.0, 16.0, 16.0], 0.0, WHITE);
                let twice = twice.map(|v| Vertex { uv: v.uv.map(|c| c * 2.0), ..v });
                draws.push(here, textured, &texture(Sampling::default()), None, Vertices::Own(&half));
                let repeated = Sampling { repeat: true, ..Default::default() };
                draws.push(here, textured, &texture(repeated), None, Vertices::Own(&twice));
                draws.push(here, textured, &texture(repeated), None, Vertices::Own(&twice));
                let large = Sampling { smooth_when_large: true, ..Default::default() };
                let small = Sampling { smooth_when_small: true, ..Default::default() };
                for (sampling, place) in
                    [(large, [8.0, 0.0, 16.0, 4.0]), (small, [8.0, 4.0, 16.0, 8.0]), (small, [0.0, 8.0, 2.0, 10.0])]
                {
                    let texture = [Texture { name: "Sampler0", view: &stripes, sampling }];
                    draws.push(here, textured, &texture, None, Vertices::Own(&face(place, 0.0, WHITE)));
                }
            });
            let texel = |x: u32, y: u32| [[RED, GREEN], [BLUE, WHITE]][y as usize % 2][x as usize % 2];
            assert_image(&what(frame), &found, |x, y| match (x, y) {
                (0..8, 0..8) => texel(x / 4, y / 4),
                (8.., 8..) => texel(x / 2, y / 2),
                (8.., 0..4) => {
                    let red = [255, 191, 64, 64, 191, 191, 64, 0][x as usize - 8];
                    [red, 255 - red, 0, 255]
                }
                (8.., 4..8) => texel(x / 2, 0),
                (0..2, 8..10) => [128, 128, 0, 255],
                _ => NOTHING,
            });
            // Two images under two samplers each, kept from one frame to the next.
            assert_eq!(canvas.packs.draws.bindings(), 4, "{frame}");
        }

        // A trace four pixels wide, a fan behind it that covers everything, then faces in front of it and at its depth.
        let lists = [(Family::Lines, Layer::Solid), (Family::Debug, Layer::Solid)];
        let found = canvas.show(&lists, |pencils, draws| {
            let end = |x| Vertex {
                position: [x, 8.0, 0.0],
                color: RED,
                normal: [1.0, 0.0, 0.0],
                line_width: 4.0,
                ..Default::default()
            };
            let trace = [2.0, 2.0, 14.0, 14.0].map(end);
            draws.push(lists[0], pencils.get(Family::Lines, "lines"), &[], None, Vertices::World(&trace));
            let around = [[8.0, 8.0], [0.0, 0.0], [0.0, 16.0], [16.0, 16.0], [16.0, 0.0], [0.0, 0.0]];
            let fan = around.map(|[x, y]| Vertex { position: [x, y, -0.5], color: GREEN, ..Default::default() });
            let fans = pencils.get(Family::Debug, "debug_triangle_fan");
            draws.push(lists[1], fans, &[], None, Vertices::World(&fan));
            let faces = [face([0.0, 0.0, 16.0, 1.0], 0.0, BLUE), face([0.0, 7.0, 16.0, 9.0], -0.5, WHITE)];
            let quads = pencils.get(Family::Debug, "debug_quads");
            draws.push(lists[1], quads, &[], None, Vertices::World(faces.as_flattened()));
        });
        assert_image(&what("trace, fan and faces"), &found, |x, y| match (x, y) {
            (2..14, 6..10) => RED,
            (_, 0) => BLUE,
            (_, 7..9) => WHITE,
            _ => GREEN,
        });
        // Nothing of a frame stays in the next one.
        let found = canvas.show(&lists, |_, _| {});
        assert_image(&what("empty frame"), &found, |_, _| NOTHING);
        assert_eq!(canvas.packs.draws.bindings(), 0);
    }
}

/// Shows the number of the first vertex of each triangle, a value past the end of the game's block, and one of the block.
const NUMBERS: [&str; 3] = [
    "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(std140) uniform DynamicTransforms { mat4 view; mat4 image; vec4 tint; vec3 offset; vec4 beyond[20]; };
layout(std140) uniform Projection { mat4 projection; };
layout(location = 0) in vec3 Position;
layout(location = 0) flat out vec4 shown;
void main() {
    float past = 0.0;
    for (int i = 0; i < 20; i++) past += dot(abs(beyond[i]), vec4(1));
    gl_Position = projection * view * vec4(Position, 1);
    shown = vec4(gl_VertexIndex / 255.0, past, offset.z, 1);
}
",
    "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(location = 0) flat in vec4 shown;
layout(location = 0) out vec4 o;
void main() { o = shown; }
",
    // Without data: a face of its own in the last column.
    "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(std140) uniform Projection { mat4 projection; };
layout(location = 0) flat out vec4 shown;
void main() {
    vec2 corner = vec2(gl_VertexIndex / 2 * 2, (gl_VertexIndex + 1) / 2 % 2 * 16);
    gl_Position = projection * vec4(corner + vec2(14, 0), 0, 1);
    shown = vec4(gl_VertexIndex / 255.0, 0, 0.6, 1);
}
",
];

/// Many packs find the corner of a face from the number of the vertex. In the game the draws of the interface follow each
/// other in one buffer, each at a multiple of the size of its vertices: the numbers of a face do not always start at a
/// multiple of four. Those of the world do the same, batch after batch: the hand starts from 0 whatever the world drew.
#[test]
fn vertices_have_the_numbers_of_the_game() {
    let Some(install) = installed() else { return };
    let [vertex, fragment, alone] = NUMBERS;
    let files = [
        ("clouds.vsh", alone),
        ("clouds.fsh", fragment),
        ("gui.vsh", vertex),
        ("gui.fsh", fragment),
        ("position_tex_color.vsh", vertex),
        ("position_tex_color.fsh", fragment),
    ];
    let shaders = accepted_pack(&install, &pack("numbers", &files));
    let here = (Family::Interface, Layer::Front);
    for (backend, device, queue) in cards() {
        let mut canvas = Canvas::new(&device, &queue, &shaders, &[Family::Interface, Family::Clouds]);
        let clouds = (Family::Clouds, Layer::Translucent);
        let found = canvas.show(&[here, clouds], |pencils, draws| {
            draws.push(clouds, pencils.get(Family::Clouds, "clouds"), &[], None, Vertices::Numbered(4));
            draws.set(Block::Transforms(Transforms { offset: [0.2, 0.4, 0.6], ..Default::default() }));
            // Other values right after them.
            draws.set(Block::Projection(one_unit_a_pixel(2.0)));
            let [plain, textured] = ["gui", "gui_textured"].map(|name| pencils.get(Family::Interface, name));
            let column = |n: f32| face([n * 2.0, 0.0, n * 2.0 + 2.0, 16.0], 0.0, WHITE);
            draws.push(here, plain, &[], None, Vertices::Interface(&column(0.0)));
            draws.push(here, textured, &[], None, Vertices::Interface(&column(1.0)));
            draws.push(here, plain, &[], None, Vertices::Interface(&column(2.0)));
            draws.push(here, textured, &[], None, Vertices::World(&column(3.0)));
            draws.push(here, plain, &[], None, Vertices::World(&column(4.0)));
            draws.push(here, plain, &[], None, Vertices::Own(&column(5.0)));
            draws.push(here, textured, &[], None, Vertices::Own(&column(6.0)));
        });
        let check = |what: &str, found: &[[u8; 4]], numbers: [u8; 8]| {
            for (column, first) in numbers.into_iter().enumerate() {
                // The first triangle of a face holds its bottom left corner, the second its top right one.
                let shown = [found[15 * 16 + column * 2], found[column * 2 + 1]];
                let expected = [[first, 0, 153, 255], [first + 2, 0, 153, 255]];
                assert_eq!(shown, expected, "{backend:?}, {what}, face {column}");
            }
        };
        // Interface: 4 x 16 bytes, then 4 x 24 from 72, then 4 x 16 from 176. World: 4 x 24, then 4 x 16 from 96.
        check("shared", &found, [0, 3, 11, 0, 6, 0, 0, 0]);

        let found = canvas.show(&[here], |pencils, draws| {
            draws.set(Block::Transforms(Transforms { offset: [0.2, 0.4, 0.6], ..Default::default() }));
            let [plain, textured] = ["gui", "gui_textured"].map(|name| pencils.get(Family::Interface, name));
            let column = |n: f32| face([n * 2.0, 0.0, n * 2.0 + 2.0, 16.0], 0.0, WHITE);
            draws.push(here, textured, &[], None, Vertices::World(&column(0.0)));
            draws.push(here, plain, &[], None, Vertices::World(&column(1.0)));
            // 160 bytes so far, no multiple of 24.
            draws.new_batch();
            draws.push(here, textured, &[], None, Vertices::World(&column(2.0)));
            draws.new_batch();
            draws.push(here, plain, &[], None, Vertices::World(&column(3.0)));
            draws.push(here, textured, &[], None, Vertices::World(&column(4.0)));
            // Like one phase of the moon among eight, or the snow after the columns of rain.
            draws.push(here, plain, &[], None, Vertices::From(20, &column(5.0)));
            draws.push(here, textured, &[], None, Vertices::From(4, &column(6.0)));
            draws.push(here, plain, &[], None, Vertices::Own(&column(7.0)));
        });
        check("batches", &found, [0, 6, 0, 0, 3, 20, 4, 0]);
    }
}

/// A program that the game accepts but that expects another kind of image is replaced by the game's own, with its partner;
/// the rest of the family stays the pack's, and the player is told.
#[test]
fn a_program_that_cannot_be_used_is_left_to_the_game() {
    let Some(install) = installed() else { return };
    let whole_numbers = "#version 330
#extension GL_ARB_separate_shader_objects : require
uniform isampler2D Sampler0;
layout(location = 0) out vec4 o;
void main() { o = vec4(texelFetch(Sampler0, ivec2(0), 0)); }
";
    let [vertex, fragment, _] = NUMBERS;
    let files = [("gui.vsh", vertex), ("gui.fsh", fragment), ("position_tex_color.fsh", whole_numbers)];
    let shaders = accepted_pack(&install, &pack("spoiled", &files));
    let spoiled = BTreeSet::from(["minecraft:core/position_tex_color".to_owned()]);
    assert_eq!(left_out(&shaders.replaced, &all_families()), spoiled);
    assert_eq!(left_out(&shaders.replaced, &[Family::Lines]), BTreeSet::new());
    assert_textured_faces_are_the_game_s(&shaders, &spoiled);
}

/// Draws a textured face with the program of the game and a plain one with that of the pack, which shows the numbers of
/// the vertices; `spoiled`: the programs that the card is said not to draw with.
#[track_caller]
fn assert_textured_faces_are_the_game_s(shaders: &PackShaderSources, spoiled: &BTreeSet<String>) {
    let here = (Family::Interface, Layer::Front);
    for (backend, device, queue) in cards() {
        let mut canvas = Canvas::new(&device, &queue, shaders, &[Family::Interface]);
        assert_eq!(canvas.left_out, *spoiled, "{backend:?}");
        let view = canvas.image(&[GREEN]);
        let found = canvas.show(&[here], |pencils, draws| {
            let [left, right] = [0.0, 8.0].map(|x| face([x, 0.0, x + 8.0, 16.0], 0.0, WHITE));
            let texture = [Texture { name: "Sampler0", view: &view, sampling: Sampling::default() }];
            let textured = pencils.get(Family::Interface, "gui_textured");
            draws.push(here, textured, &texture, None, Vertices::Own(&left));
            draws.push(here, pencils.get(Family::Interface, "gui"), &[], None, Vertices::Own(&right));
        });
        // The numbers 0 and 2.
        assert_image(&format!("{backend:?}"), &found, |x, _| if x < 8 { GREEN } else { [1, 0, 0, 255] });
    }
}

/// So is one that can be translated and that only the card refuses: nothing said it before its pipeline was made, and the
/// player has to be told all the same.
#[test]
fn a_program_that_the_card_refuses_is_left_to_the_game_and_told() {
    let Some(install) = installed() else { return };
    let [vertex, fragment, _] = NUMBERS;
    let last = wgpu::Limits::default().max_uniform_buffer_binding_size / 16;
    let too_large = format!(
        "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(std140) uniform DynamicTransforms {{ vec4 all[{}]; }};
layout(location = 0) out vec4 o;
void main() {{ o = all[{last}]; }}
",
        last + 1
    );
    let files = [("gui.vsh", vertex), ("gui.fsh", fragment), ("position_tex_color.fsh", too_large.as_str())];
    let shaders = accepted_pack(&install, &pack("refused", &files));
    assert_eq!(left_out(&shaders.replaced, &all_families()), BTreeSet::new());
    let refused = BTreeSet::from(["minecraft:core/position_tex_color".to_owned()]);
    assert_textured_faces_are_the_game_s(&shaders, &refused);

    // A card that cannot even draw with the game's own: the family is ours, and nothing of the pack is drawn with.
    let limits = wgpu::Limits { max_uniform_buffer_binding_size: 128, ..Default::default() };
    let all = BTreeSet::from(["gui", "position_tex_color"].map(|name| format!("minecraft:core/{name}")));
    for (backend, device, _) in cards_within(limits) {
        let (packs, left_out) = PackShaders::new(&device, &shaders, FORMAT, &[Family::Interface]);
        assert!(packs.is_none(), "{backend:?}");
        assert_eq!(left_out, all, "{backend:?}");
    }

    // What the warning reads once the renderer is made, even if something else holds the shaders.
    let mut packs = crate::reload::Packs::default();
    packs.set_shaders(Some(shaders.clone()));
    packs.leave_out(refused.clone());
    let told = packs.shaders_to_tell(true, false).expect("to tell");
    assert_eq!(told.left_out, refused);
}

/// Families that improved transparency draws in stages.
fn staged_families(table: &ShaderTable) -> BTreeSet<Family> {
    table.pipelines.iter().filter(|pipeline| is_stage(pipeline)).filter_map(family).collect()
}

/// The frame does not draw the stages of improved transparency with the packs: a family that has some is wholly ours
/// while the option is on, and its programs are told as left out; the others are not touched by the option.
#[test]
fn a_family_with_stages_is_ours_under_improved_transparency() {
    let (Some(install), Some(table)) = (installed(), table()) else { return };
    let plain = "#version 330\n#extension GL_ARB_separate_shader_objects : require\n\
                 layout(location = 0) out vec4 o;\nvoid main() { o = vec4(1); }\n";
    let shaders = accepted_pack(&install, &pack("staged", &[("rendertype_leash.fsh", plain), ("particle.fsh", plain)]));
    let staged = staged_families(&table);
    assert!(staged.contains(&Family::Particles) && !staged.contains(&Family::Leash), "{staged:?}");
    let drawn = [Family::Leash, Family::Particles];
    for (backend, device, _) in cards() {
        let made = |drawn: &[Family]| PackShaders::new(&device, &shaders, FORMAT, drawn).0.expect("families");
        let mut packs = made(&drawn);
        assert_eq!(packs.of_staged, BTreeSet::from(["minecraft:core/particle".to_owned()]), "{backend:?}");
        // Turned on, then off again, from one frame to the next.
        for improved in [false, true, false] {
            packs.begin(&FrameValues::default(), improved);
            let theirs = drawn.map(|family| packs.family(family).is_some());
            assert_eq!(theirs, [true, !improved], "{backend:?}, {improved}");
            assert!(packs.draw_the_world(), "{backend:?}, {improved}");
        }
        let mut packs = made(&[Family::Particles]);
        packs.begin(&FrameValues::default(), true);
        assert!(!packs.draw_the_world(), "{backend:?}: only ours are left");
    }
}

/// With the option, the solid things are drawn by another function: what the packs still draw there goes through them.
#[test]
fn both_ways_of_drawing_the_solid_things_call_the_packs() {
    let Some(table) = table() else { return };
    let staged = staged_families(&table);
    let source = include_str!("../render/terrain_draw.rs");
    let called = |function: &str| -> BTreeSet<String> {
        let body = source.split_once(&format!("fn {function}(")).expect("function").1;
        let body = body.split_once("\n    }\n").expect("its end").0;
        let after = body.split("pack_draws(Family::").skip(1);
        after.map(|rest| rest.split(',').next().unwrap_or_default().to_owned()).collect()
    };
    let without_stages: BTreeSet<String> = all_families()
        .into_iter()
        .filter(|family| !staged.contains(family))
        .map(|family| format!("{family:?}"))
        .collect();
    let classic: BTreeSet<String> = called("draw_opaque_features").intersection(&without_stages).cloned().collect();
    assert_eq!(classic, BTreeSet::from(["Leash".to_owned(), "Portals".to_owned()]));
    assert!(called("draw_solid_features").is_superset(&classic));
}

/// The player can turn the option on long after the notification.
#[test]
fn what_improved_transparency_leaves_out_is_told_when_it_is_turned_on() {
    let programs = BTreeSet::from(["minecraft:core/particle".to_owned()]);
    let mut packs = crate::reload::Packs::default();
    packs.leave_out_by_transparency(Some(&programs));
    assert!(packs.shaders_to_tell(true, false).is_none(), "no shaders");
    packs.leave_out_by_transparency(None);

    let replaced = Replaced {
        sources: Sources::default(),
        programs: BTreeSet::new(),
        chains: BTreeSet::new(),
        refused: None,
        digest: [0; 20],
        by_pack: Vec::new(),
    };
    packs.set_shaders(Some(Arc::new(PackShaderSources { replaced, unjudged: None, left_out: BTreeSet::new() })));
    let mut told = |programs: Option<&BTreeSet<String>>| {
        packs.leave_out_by_transparency(programs);
        packs.shaders_to_tell(true, false).map(|shaders| shaders.left_out.clone())
    };
    assert_eq!(told(None), Some(BTreeSet::new()), "after the load");
    assert_eq!(told(None), None);
    assert_eq!(told(Some(&programs)), Some(programs.clone()), "turned on");
    assert_eq!(told(Some(&programs)), None, "on the next frame");
    assert_eq!(told(None), None, "turned off");
    packs.set_shaders(packs.shaders.clone());
    assert_eq!(packs.shaders_to_tell(true, false).map(|s| s.left_out.clone()), Some(BTreeSet::new()), "loaded again");
}
