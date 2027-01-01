//! Terrain for the shaders of packs: its faces in the order and with the bytes that the programs of the game read, its
//! places on the card, its draws; then the pipelines of the stages of improved transparency. The images are compared in
//! `render/tests_ecarts_sh12_frame.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::mem::offset_of;

use glam::{Mat4, Vec3};
use rc_data::VersionData;
use rc_data::shader_table::{Component, Pipeline, ShaderTable};
use rc_mesh::wire::{MeshJob, MeshOptions};
use rc_testdata::{VERSION, need};
use rc_world::{Column, Container, LIGHT_BYTES, Section as Blocks, block_index};

use super::super::draws::Layer;
use super::super::oit::{StageImages, prefix};
use super::super::tests::{installed, witness_pack};
use super::super::tests_ecarts_sh09::accepted_pack;
use super::super::tests_ecarts_sh12::loaded;
use super::super::tests_ecarts_sh13::cards;
use super::super::uniforms::FrameValues;
use super::*;

const SECTIONS: i32 = 3;
/// Of every image, in the atlas of these tests.
const IMAGE: [f32; 4] = [0.25, 0.5, 0.375, 0.75];

/// The blocks of the game, without a card.
struct World {
    data: Arc<VersionData>,
    tables: Arc<Tables>,
    palette: rc_mesh::blocks::BiomePalette,
    expander: Expander,
}

impl World {
    fn new() -> Option<World> {
        let data = Arc::new(need(rc_data::load_or_prepare(VERSION, |_| {}).ok(), "game data")?);
        let lang = crate::resources::LanguageToLoad { code: "en_us", in_use: None };
        let atlases = super::super::atlas::settings(&Default::default(), 8192);
        let options = crate::resources::LoadOptions { lang, atlases, reload: crate::pack_shaders::USUAL };
        let loaded = crate::resources::load(&data, &[], &options, &Default::default(), &mut |_| {});
        let loaded = need(loaded, "resources of the game")?;
        let plains = ["minecraft:plains".to_owned()];
        let palette = rc_mesh::blocks::biome_palette(&data.world_types(), &loaded.colormaps, &plains);
        let expander = Expander {
            tables: loaded.tables.clone(),
            offsets: loaded.tables.offset_table(),
            places: vec![IMAGE; loaded.models.texture_names.len()],
            stamp: 0,
        };
        Some(World { data, tables: loaded.tables, palette, expander })
    }

    /// `name`: of a block, then what to add to its first state.
    fn state(&self, name: &str) -> u32 {
        let (name, rank) = name.split_once('+').unwrap_or((name, "0"));
        let name = format!("minecraft:{name}");
        let first = self.data.blocks.iter().find(|block| block.name == name).expect("block").first_state;
        first + rank.parse::<u32>().expect("rank of a state")
    }

    /// Mesh of the column (0, 0) that holds these blocks, in full light.
    fn mesh(&self, blocks: &[([i32; 3], &str)], opts: MeshOptions) -> BlockMesh {
        let direct_bits = (u32::BITS - (self.data.states.len() as u32 - 1).leading_zeros()) as u8;
        let section = |section: i32| {
            let mut states = vec![0; 4096];
            for ([x, y, z], name) in blocks.iter().filter(|([_, y, _], _)| y >> 4 == section) {
                states[block_index(*x as usize, (y & 15) as usize, *z as usize)] = self.state(name);
            }
            Blocks {
                non_empty: states.iter().filter(|state| **state != 0).count() as i16,
                blocks: Container::pack(&states, 4, 8, direct_bits),
                biomes: Container::pack(&[0; 4096], 1, 8, 6),
            }
        };
        let light = |levels: u8| vec![Some(Arc::new([levels; LIGHT_BYTES])); SECTIONS as usize + 2].into();
        let column = Column {
            x: 0,
            z: 0,
            sections: (0..SECTIONS).map(section).collect(),
            sky_light: light(0xff),
            block_light: light(0x33),
            heightmaps: Vec::new(),
        };
        let mut job = MeshJob::gather(Arc::new(column), 1, |_, _| None);
        job.opts = opts;
        rc_mesh::blocks::mesh(&job, &self.tables, &self.palette, 0)
    }

    fn expanded(&self, blocks: &[([i32; 3], &str)], opts: MeshOptions) -> Expanded {
        self.expander.expand(&self.mesh(blocks, opts), &rc_mesh::wire::SHADE_DEFAULT)
    }
}

/// A face as the programs of the game see it, its shape with it.
#[derive(Clone, Debug, PartialEq)]
struct Whole {
    place: [u8; 4],
    tint: [u8; 4],
    brightness: [u8; CORNERS],
    light: [[u8; 2]; CORNERS],
    /// Place from the block, then in the atlas.
    corners: [[f32; 5]; CORNERS],
}

impl Whole {
    /// From the lowest corner of the section.
    fn position(&self, corner: usize) -> [f32; 3] {
        [0, 1, 2].map(|axis| (f32::from(self.place[axis]) - 7.0) / 15.0 + self.corners[corner][axis])
    }

    fn color(&self, corner: usize) -> [f32; 3] {
        [1, 2, 3].map(|i| f32::from(self.tint[i]) * f32::from(self.brightness[corner]) / 255.0)
    }
}

/// The faces of a layer, by section.
fn faces(expanded: &Expanded, layer: usize) -> Vec<Vec<Whole>> {
    let before: u32 = (0..layer).map(|layer| expanded.count(layer)).sum();
    let whole = |face: &FaceRecord| {
        let Shape(corners) = expanded.shapes[face.shape as usize];
        assert!(corners.iter().all(|corner| corner[5..] == [0.0; 3]) && face._unused == [0; 2]);
        let corners = corners.map(|[x, y, z, u, v, ..]| [x, y, z, u, v]);
        let FaceRecord { place, tint, brightness, light, .. } = *face;
        Whole { place, tint, brightness, light, corners }
    };
    let of_section = |ends: &[u32]| &expanded.faces[(before + ends[0]) as usize..(before + ends[1]) as usize];
    expanded.starts[layer].windows(2).map(|ends| of_section(ends).iter().map(whole).collect()).collect()
}

fn sorted(mut faces: Vec<Whole>) -> Vec<Whole> {
    faces.sort_by_key(|face| format!("{face:?}"));
    faces
}

fn pipelines(table: &ShaderTable) -> BTreeMap<&str, &Pipeline> {
    let short = |pipeline: &'_ Pipeline| pipeline.name.trim_start_matches("minecraft:pipeline/").len();
    table.pipelines.iter().map(|p| (&p.name[p.name.len() - short(p)..], p)).collect()
}

fn table() -> Option<ShaderTable> {
    need(super::super::pipelines::table(), "pipelines of the installed game")
}

/// The faces of a block of the game, written by hand: down, up, north, south, west, east.
#[test]
fn the_faces_of_a_block_have_the_corners_of_the_game() {
    let Some(world) = World::new() else { return };
    // In the second section of its column.
    let expanded = world.expanded(&[([3, 20, 5], "iron_block")], MeshOptions::default());
    // Light of a face that nothing shades, by its direction: half, all, eight tenths, six tenths of 255.
    let expected = [
        (127, [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]]),
        (255, [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]]),
        (204, [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]]),
        (204, [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]]),
        (153, [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]]),
        (153, [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]]),
    ];
    let [left, top, right, bottom] = IMAGE;
    let uv = [[left, top], [left, bottom], [right, bottom], [right, top]];
    let expected = expected.map(|(gray, corners)| Whole {
        // 3, 4 and 5 blocks in the section.
        place: [52, 67, 82, 0],
        tint: [0, 255, 255, 255],
        brightness: [gray; 4],
        // 3 from the blocks, 15 from the sky.
        light: [[48, 240]; 4],
        corners: std::array::from_fn(|i| {
            let [x, y, z] = corners[i].map(|v: u8| f32::from(v));
            [x, y, z, uv[i][0], uv[i][1]]
        }),
    });
    assert_eq!(expanded.starts[0], [0, 0, 6, 6]);
    assert_eq!(sorted(faces(&expanded, 0)[1].clone()), sorted(expected.to_vec()));
    assert!(expanded.faces.len() == 6 && expanded.centers.is_empty() && expanded.starts[1] == [0; 4]);
    // Another block like it has faces of its own, that share the corners.
    let two = world.expanded(&[([3, 20, 5], "iron_block"), ([9, 40, 9], "iron_block")], MeshOptions::default());
    assert_eq!([two.faces.len(), two.shapes.len()], [12, 6]);
}

/// A corner that a block stands over is darker by a fifth, by three fifths with three of them; the grass takes the green
/// of its biome.
#[test]
fn smooth_light_and_tints_go_to_the_corners() {
    let Some(world) = World::new() else { return };
    let top = |expanded: &Expanded| {
        let of_section = &faces(expanded, 0)[1];
        let is_top = |face: &&Whole| face.place == [52, 67, 82, 0] && face.corners.iter().all(|c| c[1] == 1.0);
        let found: Vec<_> = of_section.iter().filter(is_top).cloned().collect();
        assert_eq!(found.len(), 1, "{of_section:?}");
        found[0].clone()
    };
    let over = [[4, 21, 5], [3, 21, 6], [4, 21, 6]].map(|at| (at, "iron_block"));
    let shaded = world.expanded(&[&[([3, 20, 5], "iron_block")], &over[..]].concat(), MeshOptions::default());
    // North-west, south-west, south-east, north-east.
    assert_eq!(top(&shaded).brightness, [255, 204, 102, 204]);
    let flat = world.expanded(
        &[([3, 20, 5], "iron_block"), ([4, 21, 5], "iron_block")],
        MeshOptions { ao: false, ..MeshOptions::default() },
    );
    assert_eq!(top(&flat).brightness, [255; 4]);

    // Its first state has snow on it.
    let grass = top(&world.expanded(&[([3, 20, 5], "grass_block+1")], MeshOptions::default()));
    let green = world.palette[0][0].to_le_bytes();
    assert_eq!((grass.tint, grass.brightness), ([0, green[2], green[1], green[0]], [255; 4]));
}

/// Our short forms of the plants that stand off the middle of their block and of the two sides of the water are written
/// out like what they are short for, in the section they are in: to the nearest fifteenth of a block for the places, and to
/// what a colour cut to whole numbers loses.
#[test]
fn short_forms_are_written_out_whole() {
    let Some(world) = World::new() else { return };
    let mut blocks = vec![([2, 17, 3], "short_grass"), ([5, 18, 3], "poppy"), ([9, 40, 12], "short_grass")];
    blocks.extend((0..9).map(|i| ([4 + i % 3, 20, 8 + i / 3], "water")));
    blocks.extend([([10, 21, 9], "red_stained_glass"), ([11, 21, 9], "ice"), ([1, 1, 1], "lava")]);
    let short = world.expanded(&blocks, MeshOptions::default());
    let whole = MeshOptions { offset_faces: false, water_double: false, ..MeshOptions::default() };
    let whole = world.expanded(&blocks, whole);
    assert_eq!(short.starts, whole.starts);
    let counts = [0, 1, 2].map(|layer| short.starts[layer].last().copied().unwrap_or(0));
    assert!(counts.iter().all(|faces| *faces > 0), "{counts:?}");
    for layer in 0..3 {
        for (section, (short, whole)) in faces(&short, layer).into_iter().zip(faces(&whole, layer)).enumerate() {
            let mut left = whole;
            for face in short {
                let alike = |other: &Whole| {
                    let near = |a: &[f32], b: &[f32], most: f32| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= most);
                    (0..CORNERS).all(|i| {
                        near(&face.position(i), &other.position(i), 0.034)
                            && near(&face.color(i), &other.color(i), 2.0)
                            && near(&face.corners[i][3..], &other.corners[i][3..], 1e-6)
                    }) && face.light == other.light
                };
                let found = left.iter().position(alike);
                let found = found.unwrap_or_else(|| panic!("layer {layer}, section {section}: {face:?}"));
                left.swap_remove(found);
            }
            assert!(left.is_empty(), "layer {layer}, section {section}: {left:?}");
        }
    }
    assert_eq!(short.faces.len(), counts.iter().sum::<u32>() as usize);
    assert_eq!(short.bytes(), short.faces.len() * 32 + short.shapes.len() * 128);

    // The top of the water is seen from under it too: the same corners the other way round.
    let water = &faces(&short, 2)[1];
    let turned = |face: &Whole| {
        let (corners, brightness, light) = (face.corners, face.brightness, face.light);
        let order = [0, 3, 2, 1];
        Whole {
            corners: order.map(|i: usize| corners[i]),
            brightness: order.map(|i: usize| brightness[i]),
            light: order.map(|i: usize| light[i]),
            ..face.clone()
        }
    };
    let both = water.iter().filter(|face| water.contains(&turned(face))).count();
    assert!(both >= 9 * 2, "{both} faces of water have two sides");

    // A middle each, on the diagonal of the face, from the lowest corner of the column.
    assert_eq!(short.centers.len(), short.count(2) as usize);
    let sections = faces(&short, 2);
    let from_corners = sections.iter().enumerate().flat_map(|(section, faces)| {
        faces.iter().map(move |face| {
            let height = [0.0, (section * 16) as f32, 0.0];
            [0, 1, 2].map(|axis| (face.position(0)[axis] + face.position(2)[axis]) / 2.0 + height[axis])
        })
    });
    for (center, expected) in short.centers.iter().zip(from_corners) {
        assert!((0..3).all(|axis| (center[axis] - expected[axis]).abs() < 1e-5), "{center:?}, not {expected:?}");
    }
}

/// The surface of a lake has an order too, though its faces never hide one another where they are: the program of a pack
/// may raise waves on it. The order is read on the card in `render/tests_ecarts_sh12_frame.rs`.
#[test]
fn a_flat_pool_can_be_sorted() {
    let Some(world) = World::new() else { return };
    let mut blocks = Vec::new();
    for i in 0..25 {
        let [x, z] = [i % 5, i / 5];
        let shore = x == 0 || x == 4 || z == 0 || z == 4;
        blocks.extend([([x, 19, z], "stone"), ([x, 20, z], if shore { "stone" } else { "water" })]);
    }
    let pool = world.expanded(&blocks, MeshOptions::default());
    let water = &faces(&pool, 2)[1];
    let height = water[0].position(0)[1];
    assert!(water.iter().all(|face| (0..CORNERS).all(|i| face.position(i)[1] == height)), "not flat");
    // Two sides for each block of water.
    assert_eq!([water.len(), pool.centers.len()], [18; 2]);
}

/// A tint and four shades make the colours of a quad that carries its own: the tint is that of the brightest corner.
#[test]
fn a_quad_with_colors_has_one_tint() {
    let Some(world) = World::new() else { return };
    let quad = FluidQuad {
        corners: [
            [3.0, 20.5, 5.0, 0.0, 0.0],
            [3.0, 20.5, 6.0, 0.0, 1.0],
            [4.0, 20.5, 6.0, 1.0, 1.0],
            [4.0, 20.5, 5.0, 1.0, 0.0],
        ],
        colors: [0xff40_80c0, 0xff20_4060, 0xff00_0000, 0xff10_2030],
        light: [0xf030; 4],
        texture: 0,
    };
    let mut shapes = Shapes::default();
    let face = world.expander.quad(&quad, 1, &mut shapes);
    assert_eq!((face.place, face.tint), ([52, 67, 82, 0], [0, 0x40, 0x80, 0xc0]));
    assert_eq!((face.brightness, face.light), ([255, 128, 0, 64], [[0x30, 0xf0]; 4]));
    assert_eq!(
        shapes.all[0].0.map(|corner| [corner[0], corner[1], corner[2]]),
        [[0.0, 0.5, 0.0], [0.0, 0.5, 1.0], [1.0, 0.5, 1.0], [1.0, 0.5, 0.0]]
    );
    // All black: the tint says it.
    let dark = world.expander.quad(&FluidQuad { colors: [0xff00_0000; 4], ..quad }, 1, &mut shapes);
    assert_eq!((dark.tint, dark.shape), ([0; 4], face.shape), "the same corners are kept once");
}

/// Bytes of the faces, then those of the places of the sections and of the commands that the pipelines of the game
/// declare.
#[test]
fn the_card_reads_the_bytes_of_the_game() {
    let face = [
        offset_of!(FaceRecord, place),
        offset_of!(FaceRecord, tint),
        offset_of!(FaceRecord, brightness),
        offset_of!(FaceRecord, light),
        offset_of!(FaceRecord, shape),
    ];
    assert_eq!((face, size_of::<FaceRecord>(), size_of::<Shape>()), ([0, 4, 8, 12, 20], 32, 128));
    let Some(table) = table() else { return };
    let section = [
        ("ChunkPosition", offset_of!(Section, origin), Component::Sint32, 3),
        ("ChunkVisibility", offset_of!(Section, visibility), Component::Float32, 1),
        ("BufferStartOffsets", offset_of!(Section, faces), Component::Sint32, 2),
    ];
    let expected = [(0, size_of::<Section>(), &section[..])];
    let expected = expected.map(|(slot, stride, attributes)| {
        let attributes: BTreeSet<_> = attributes
            .iter()
            .map(|(name, offset, component, count)| format!("{name} {offset} {component:?} {count}"))
            .collect();
        // The place changes from one section to the next.
        (slot, stride as u32, 1, attributes)
    });
    let pipelines = pipelines(&table);
    let ours = Stage::ALL.map(|stage| format!("{}_terrain_translucent_multi_draw", prefix(stage)));
    let others = ["solid", "cutout", "translucent"].map(|layer| format!("terrain_{layer}_multi_draw"));
    for name in ours.iter().chain(&others) {
        let buffers: Vec<_> = pipelines[name.as_str()]
            .vertex_buffers
            .iter()
            .map(|buffer| {
                let attributes = buffer.attributes.iter().map(|attribute| {
                    let format = attribute.format;
                    format!("{} {} {:?} {}", attribute.name, attribute.offset, format.component, format.count)
                });
                (buffer.slot, buffer.stride, buffer.step_rate, attributes.collect::<BTreeSet<_>>())
            })
            .collect();
        assert_eq!(buffers, expected, "{name}");
    }
    assert_eq!(size_of::<Command>() as u64, size_of::<wgpu::util::DrawIndexedIndirectArgs>() as u64);
}

/// Each pipeline of the stages stands in for one that blends, that reads the same vertices: none is left out.
#[test]
fn every_stage_stands_in_for_what_blends() {
    let Some(table) = table() else { return };
    let pipelines = pipelines(&table);
    let mut kinds = BTreeSet::new();
    for (name, pipeline) in &pipelines {
        let kind = *name;
        if !pipelines.contains_key(format!("{}_{kind}", prefix(Stage::Bounds)).as_str()) {
            continue;
        }
        kinds.insert(kind);
        let blends = pipeline.targets.iter().flatten().any(|target| target.blend.is_some());
        // The stages of these lines are never drawn: only opaque ones use them, which go with the solids. The clouds are only
        // laid at once in the stages.
        assert_eq!(blends, !["lines_solid_with_depth_bias", "blit_clouds"].contains(name), "{name}");
        assert!(!name.starts_with("oit_"), "{name}");
        for stage in Stage::ALL {
            let instead = format!("{}_{kind}", prefix(stage));
            let instead = pipelines.get(instead.as_str()).unwrap_or_else(|| panic!("{name}: no {instead}"));
            assert_eq!(instead.vertex_buffers, pipeline.vertex_buffers, "{name}, {}", instead.name);
            assert_eq!(instead.topology, pipeline.topology, "{name}, {}", instead.name);
        }
    }
    // Whole images.
    let alone = ["oit_composite", "oit_depth_bounds_cull"];
    let of_the_game: BTreeSet<_> =
        pipelines.keys().filter(|name| name.starts_with("oit_") && !alone.contains(name)).copied().collect();
    let known: BTreeSet<String> =
        kinds.iter().flat_map(|kind| Stage::ALL.map(|stage| format!("{}_{kind}", prefix(stage)))).collect();
    assert_eq!(known.iter().map(String::as_str).collect::<BTreeSet<_>>(), of_the_game);
}

/// Improved transparency is turned on, then off, from one frame to the next: what blends goes to its three stages, or
/// back to its only drawing. Nothing is kept for the terrain of a pack that does not draw it.
#[test]
fn the_water_goes_to_the_stages_and_back() {
    let (Some(install), Some(world)) = (installed(), World::new()) else { return };
    let water = world.mesh(&[([3, 20, 5], "water")], MeshOptions::default());
    let folder = witness_pack(&install, "stages-of-the-terrain");
    let shaders = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        let gpu = (&device, &queue);
        let mut others = loaded(gpu, &shaders, &folder, &[Family::Clouds]).expect("clouds");
        others.load_terrain(&device, &world.tables);
        assert!(others.terrain.is_none(), "{backend:?}");

        let mut packs = loaded(gpu, &shaders, &folder, &[Family::Terrain]).expect("terrain");
        packs.load_terrain(&device, &world.tables);
        let image = |format| {
            let size = wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 };
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let terrain = packs.terrain.as_mut().expect("terrain");
        let column = terrain.expander.expand(&water, &rc_mesh::wire::SHADE_DEFAULT);
        let order = || (0..column.count(2)).collect();
        assert!(terrain.send((&queue, &mut Uploader::new(&device, true)), &column, order).faces() > 0);
        let levels = image(wgpu::TextureFormat::Rgba8Unorm);
        let read = || image(wgpu::TextureFormat::Rgba16Float).create_view(&Default::default());
        let stages = StageImages { bounds: read(), coefficients: [read(), read()] };
        let fog = rc_env::Fog {
            color: [0.0; 4],
            env_start: 1.0,
            env_end: 2.0,
            render_start: 1.0,
            render_end: 2.0,
            sky_end: 1.0,
            cloud_end: 1.0,
        };
        for improved in [false, true, false] {
            // A card that cannot blend the bounds has no improved transparency.
            let improved = improved && device.features().contains(wgpu::Features::FLOAT32_BLENDABLE);
            packs.begin(&FrameValues { size: (16, 16), ..Default::default() }, improved.then(|| stages.clone()));
            packs.draws.set(Block::Projection(Mat4::IDENTITY));
            packs.record_terrain(&View { rotation: Mat4::IDENTITY, eye: Vec3::ZERO, fog: &fog }, &levels);
            // Of the page where a column of water went.
            let held = &packs.terrain.as_ref().expect("terrain").held;
            assert_eq!(held.len(), 1);
            let of = |part: Part| held[0][part.index()].is_some();
            assert!(of(Part::Solid) && of(Part::Cutout), "{backend:?}, {improved}");
            assert_eq!(of(Part::Translucent), !improved, "{backend:?}, {improved}");
            assert_eq!(Stage::ALL.map(|stage| of(Part::Stage(stage))), [improved; 3], "{backend:?}, {improved}");
        }
    }
}

/// What goes through the stages is what shows what is behind it: the usual outline does, the two lines of the one in high
/// contrast do not, and stay with the solids, the coloured one over the black one.
#[test]
fn an_outline_in_high_contrast_is_not_gathered() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "outline-in-the-stages");
    let shaders = accepted_pack(&install, &folder);
    for (backend, device, queue) in cards() {
        if !device.features().contains(wgpu::Features::FLOAT32_BLENDABLE) {
            continue;
        }
        let mut packs = loaded((&device, &queue), &shaders, &folder, &[Family::Lines]).expect("lines");
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let camera = crate::glyph_pool::tests::Target::new(&device, &queue, Mat4::IDENTITY, Vec3::ZERO).cam_layout;
        let mut outline = crate::outline::Outline::new(&device, &camera, format);
        let debug = crate::debug_render::DebugLines::new(&device, &camera, format);
        let block = [rc_data::Aabb { min: [0.0; 3], max: [1.0; 3] }];
        let read = || {
            let image = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            image.create_view(&Default::default())
        };
        let stages = StageImages { bounds: read(), coefficients: [read(), read()] };
        let fog = rc_env::Fog {
            color: [0.0; 4],
            env_start: 1.0,
            env_end: 2.0,
            render_start: 1.0,
            render_end: 2.0,
            sky_end: 1.0,
            cloud_end: 1.0,
        };
        let seen = [Layer::Solid, Layer::Blended, Layer::Translucent].into_iter().chain(Stage::ALL.map(Layer::Stage));
        for (improved, high_contrast, translucent) in (0..8).map(|case| (case & 1 != 0, case & 2 != 0, case & 4 != 0)) {
            let case =
                format!("{backend:?}: improved {improved}, high contrast {high_contrast}, translucent {translucent}");
            outline.high_contrast = high_contrast;
            outline.set(Some((0, &block, [-0.5, -0.5, -4.0], translucent)));
            packs.begin(&FrameValues { size: (16, 16), ..Default::default() }, improved.then(|| stages.clone()));
            packs.draws.set(Block::Projection(Mat4::IDENTITY));
            packs.record_lines(&View { rotation: Mat4::IDENTITY, eye: Vec3::ZERO, fog: &fog }, &outline, &debug, 16);

            let pipelines = &packs.families[&Family::Lines];
            let named = |name: &str| pipelines.get(name).expect("a pipeline of the lines");
            let expected: Vec<_> = if high_contrast {
                ["lines_solid", "lines_solid_with_depth_bias"].map(|name| (Layer::Solid, named(name))).into()
            } else if improved {
                let instead = named("lines_translucent_no_depth_write").stages.get().expect("its stages");
                Stage::ALL.map(Layer::Stage).into_iter().zip(instead).collect()
            } else {
                vec![(if translucent { Layer::Translucent } else { Layer::Blended }, named("lines_translucent"))]
            };
            let found: Vec<_> = seen
                .clone()
                .flat_map(|layer| packs.draws.pipelines_of(Family::Lines, layer).into_iter().map(move |p| (layer, p)))
                .collect();
            assert_eq!(found.len(), expected.len(), "{case}");
            for (rank, (found, expected)) in found.iter().zip(&expected).enumerate() {
                assert!(found.0 == expected.0 && Arc::ptr_eq(found.1, expected.1), "{case}: draw {rank}");
            }
        }
    }
}

/// A mesh goes where it was made for; made for what is no longer there, it is made again.
#[test]
fn a_mesh_for_other_shaders_is_made_again() {
    let Some(world) = World::new() else { return };
    let by = |stamp: u32| Expander { stamp, ..empty_expander(&world) };
    let written = |stamp: u32| {
        let mesh = world.mesh(&[], MeshOptions::default());
        Some(by(stamp).expand(&mesh, &rc_mesh::wire::SHADE_DEFAULT))
    };
    assert!(matches!(Sending::of(None, None), Sending::Ours));
    assert!(matches!(Sending::of(Some(&by(1)), written(1)), Sending::ToPacks(column) if column.stamp == 1));
    // The atlas was made again, the pack was removed, a pack was added.
    assert!(matches!(Sending::of(Some(&by(2)), written(1)), Sending::Again));
    assert!(matches!(Sending::of(None, written(1)), Sending::Again));
    assert!(matches!(Sending::of(Some(&by(1)), None), Sending::Again));
}

impl Terrain {
    /// Order in which the card draws the translucent faces of a column, by their ranks in it.
    #[cfg(windows)] // like the frames it is read for
    pub(crate) fn order_on_card(&self, device: &wgpu::Device, queue: &wgpu::Queue, place: Place) -> Vec<u32> {
        let (rank, first) = split(place.translucent.0);
        let page = self.order.page(rank).expect("an order");
        let bytes = crate::render::upload::tests::read(device, queue, &page.buffer);
        let start = first as usize * FACE_INDEX_BYTES as usize;
        let bytes = &bytes[start..start + place.translucent.1 as usize * FACE_INDEX_BYTES as usize];
        let indices: &[[u32; INDICES as usize]] = bytemuck::cast_slice(bytes);
        let face = |indices: &[u32; INDICES as usize]| {
            let first = indices[0];
            assert_eq!(*indices, [0, 1, 2, 2, 3, 0].map(|corner| first + corner));
            first / CORNERS as u32
        };
        indices.iter().map(face).collect()
    }
}

fn empty_expander(world: &World) -> Expander {
    Expander { tables: world.tables.clone(), offsets: Vec::new(), places: Vec::new(), stamp: 0 }
}

/// Buffers follow what is held: a new one when the others are full, none left when everything has gone.
#[test]
fn buffers_go_away_with_the_columns() {
    for (backend, device, _) in cards() {
        for (holds, bytes) in [(Holds::Faces, 32), (Holds::Order, 24)] {
            let case = format!("{backend:?}, {holds:?}");
            let mut pages = Pages::new(holds);
            assert_eq!((pages.take(&device, 0), pages.bytes()), (None, [0; 2]), "{case}: nothing is made for nothing");
            // More than a buffer of any size holds.
            assert_eq!(pages.take(&device, (1 << PAGE_SHIFT) + 1), None, "{case}");
            // Two of these do not fit in the smallest buffer.
            let pieces = (PAGE_BYTES.start / bytes) as u32 / 2 + 1;
            let places = [(); 3].map(|()| pages.take(&device, pieces).expect("room"));
            assert_eq!(places.map(split), [(0, 0), (1, 0), (2, 0)], "{case}");
            let [held, all] = pages.bytes();
            assert_eq!(held, 3 * u64::from(pieces) * bytes, "{case}");
            assert!(all >= held, "{case}");
            pages.give_back((places[1], pieces));
            assert!(pages.page(1).is_none(), "{case}: nothing is in this one");
            // Beside another one, then in the place left free.
            assert_eq!(pages.take(&device, 10).map(split), Some((0, pieces)), "{case}");
            assert_eq!(pages.take(&device, pieces).map(split), Some((2, pieces)), "{case}: the third holds more");
            for place in
                [(places[0], pieces), (split_back(0, pieces), 10), (places[2], pieces), (split_back(2, pieces), pieces)]
            {
                pages.give_back(place);
            }
            assert_eq!(pages.bytes(), [0; 2], "{case}");
            assert!(pages.pages.iter().all(Option::is_none), "{case}");
        }
    }
}

fn split_back(page: u32, at: u32) -> u32 {
    page << PAGE_SHIFT | at
}

/// A draw per section and layer; what hides goes buffer after buffer, what blends from the farthest to the nearest.
#[test]
fn a_section_is_a_draw_with_its_place() {
    let Some(world) = World::new() else { return };
    for (backend, device, queue) in cards() {
        let mut up = Uploader::new(&device, true);
        let mut terrain = Terrain::new(&device, empty_expander(&world));
        // Pieces of 32 bytes: 8 for two shapes, then the faces.
        let near = Place { held: (split_back(1, 100), 34), shapes: 8, opaque: 20, translucent: (split_back(0, 7), 6) };
        let far = Place { held: (split_back(0, 0), 18), shapes: 4, opaque: 9, translucent: (split_back(1, 0), 5) };
        // Of the near column: 3 solid faces then 12 in its two sections, 5 cut out in the second one, 2 then 4 translucent.
        let of_near: [&[u32]; 3] = [&[0, 3, 15], &[0, 0, 5], &[0, 2, 6]];
        let of_far: [&[u32]; 3] = [&[0, 0, 9], &[0, 0, 0], &[0, 0, 5]];
        terrain.begin_lists();
        assert_eq!(terrain.list((2, -1), near, of_near, 1, -64), 12 + 5 + 4, "{backend:?}");
        assert_eq!(terrain.list((2, -1), near, of_near, 0, -64), 3 + 2, "{backend:?}");
        assert_eq!(terrain.list((3, -4), far, of_far, 0, -64), 0, "{backend:?}: an empty section");
        assert_eq!(terrain.list((3, -4), far, of_far, 1, -64), 9 + 5, "{backend:?}");
        terrain.end_lists((&queue, &mut up));
        assert_eq!(terrain.draw_counts(), [3, 1, 3], "{backend:?}");

        let command = |faces: u32, first_index: u32, section: u32| Command {
            indices: faces * 6,
            instances: 1,
            first_index,
            base_vertex: 0,
            first_instance: section,
        };
        // Solid: the first buffer, then the second one. The indices of the translucent faces are where they are.
        let expected = [
            command(9, 0, 5),
            command(12, 0, 0),
            command(3, 0, 3),
            command(5, 0, 1),
            command(5, 0, 6),
            command(2, 7 * 6, 4),
            command(4, (7 + 2) * 6, 2),
        ];
        assert_eq!(terrain.commands, expected, "{backend:?}");
        let batch = |read: Read, first: u32, count: u32| Batch { read, first, count };
        let batches = [
            vec![batch((0, None), 0, 1), batch((1, None), 1, 2)],
            vec![batch((1, None), 3, 1)],
            vec![batch((0, Some(1)), 4, 1), batch((1, Some(0)), 5, 2)],
        ];
        assert_eq!(terrain.batches, batches, "{backend:?}");

        // The fade of a column goes to all its sections.
        let shown = |(x, _): (i32, i32)| if x == 2 { 0.25 } else { 1.0 };
        terrain.send_sections((&queue, &mut up), true, true, shown);
        let near = |y: i32, faces: i32| Section { origin: [32, y, -16], visibility: 0.25, faces, shapes: 200 };
        let far = |faces: i32| Section { origin: [48, -48, -64], visibility: 1.0, faces, shapes: 0 };
        // Counted by 16 bytes: solid, cutout then translucent faces of a column, these from the first one of the column.
        let expected = [
            near(-48, 2 * (100 + 8 + 3)),
            near(-48, 2 * (100 + 8 + 15)),
            near(-48, 2 * (100 + 8 + 20)),
            near(-64, 2 * (100 + 8)),
            near(-64, 2 * (100 + 8 + 20)),
            far(2 * 4),
            far(2 * (4 + 9)),
        ];
        assert_eq!(terrain.sections, expected, "{backend:?}");
        // Once more after the last fade, then no more.
        terrain.send_sections((&queue, &mut up), false, false, |_| 1.0);
        assert!(terrain.sections.iter().all(|section| section.visibility == 1.0), "{backend:?}");
        terrain.send_sections((&queue, &mut up), false, false, |_| 0.5);
        assert!(terrain.sections.iter().all(|section| section.visibility == 1.0), "{backend:?}");
    }
}
