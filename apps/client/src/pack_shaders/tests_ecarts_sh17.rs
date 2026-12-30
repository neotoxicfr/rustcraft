//! Terrain for the shaders of packs: its corners in the order and with the bytes that the programs of the game read, its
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
use super::super::oit::{StageImages, in_stages, prefix};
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
        let options = crate::resources::LoadOptions { lang, atlases };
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

/// The faces of a layer, by section.
fn faces(expanded: &Expanded, layer: usize) -> Vec<Vec<[Corner; CORNERS]>> {
    let solid = expanded.starts[0].last().copied().unwrap_or(0) as usize;
    let of_layer = match layer {
        0 => &expanded.opaque[..solid * CORNERS],
        1 => &expanded.opaque[solid * CORNERS..],
        _ => &expanded.translucent,
    };
    let (faces, []) = of_layer.as_chunks::<CORNERS>() else { panic!("corners of half a face") };
    expanded.starts[layer].windows(2).map(|ends| faces[ends[0] as usize..ends[1] as usize].to_vec()).collect()
}

fn sorted(mut faces: Vec<[Corner; CORNERS]>) -> Vec<[Corner; CORNERS]> {
    faces.sort_by(|a, b| bytemuck::cast_slice::<_, u8>(a).cmp(bytemuck::cast_slice(b)));
    faces
}

fn pipelines(table: &ShaderTable) -> BTreeMap<&str, &Pipeline> {
    let short = |pipeline: &'_ Pipeline| pipeline.name.trim_start_matches("minecraft:pipeline/").len();
    table.pipelines.iter().map(|p| (&p.name[p.name.len() - short(p)..], p)).collect()
}

fn table() -> Option<ShaderTable> {
    need(super::super::pipelines::table(), "pipelines of the installed game")
}

/// The corners of a block of the game, written by hand: down, up, north, south, west, east.
#[test]
fn the_faces_of_a_block_have_the_corners_of_the_game() {
    let Some(world) = World::new() else { return };
    // In the second section of its column.
    let expanded = world.expanded(&[([3, 20, 5], "iron_block")], MeshOptions::default());
    let (x0, y0, z0) = (3.0, 4.0, 5.0);
    let (x1, y1, z1) = (4.0, 5.0, 6.0);
    // Light of a face that nothing shades, by its direction: half, all, eight tenths, six tenths of 255.
    let expected = [
        (127, [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]]),
        (255, [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]]),
        (204, [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]]),
        (204, [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]]),
        (153, [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]]),
        (153, [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]]),
    ];
    let [left, top, right, bottom] = IMAGE;
    let uv = [[left, top], [left, bottom], [right, bottom], [right, top]];
    let expected = expected.map(|(gray, corners)| {
        std::array::from_fn(|i| Corner {
            position: corners[i],
            color: [gray, gray, gray, 255],
            uv: uv[i],
            // 3 from the blocks, 15 from the sky.
            light: [48, 240],
        })
    });
    assert_eq!(expanded.starts[0], [0, 0, 6, 6]);
    assert_eq!(sorted(faces(&expanded, 0)[1].clone()), sorted(expected.to_vec()));
    assert!(expanded.translucent.is_empty() && expanded.centers.is_empty() && expanded.starts[1] == [0; 4]);
}

/// A corner that a block stands over is darker by a fifth, by three fifths with three of them; the grass takes the green
/// of its biome.
#[test]
fn smooth_light_and_tints_go_to_the_corners() {
    let Some(world) = World::new() else { return };
    let top = |expanded: &Expanded| {
        let of_section = &faces(expanded, 0)[1];
        let is_top = |face: &&[Corner; CORNERS]| {
            face.iter().all(|c| c.position[1] == 5.0) && face[0].position[0] == 3.0 && face[0].position[2] == 5.0
        };
        let found: Vec<_> = of_section.iter().filter(is_top).copied().collect();
        assert_eq!(found.len(), 1, "{of_section:?}");
        found[0]
    };
    let over = [[4, 21, 5], [3, 21, 6], [4, 21, 6]].map(|at| (at, "iron_block"));
    let shaded = world.expanded(&[&[([3, 20, 5], "iron_block")], &over[..]].concat(), MeshOptions::default());
    // North-west, south-west, south-east, north-east.
    assert_eq!(top(&shaded).map(|corner| corner.color[0]), [255, 204, 102, 204]);
    let flat = world.expanded(
        &[([3, 20, 5], "iron_block"), ([4, 21, 5], "iron_block")],
        MeshOptions { ao: false, ..MeshOptions::default() },
    );
    assert_eq!(top(&flat).map(|corner| corner.color[0]), [255; 4]);

    // Its first state has snow on it.
    let grass = top(&world.expanded(&[([3, 20, 5], "grass_block+1")], MeshOptions::default()));
    let green = world.palette[0][0].to_le_bytes();
    assert!(grass.iter().all(|corner| corner.color == [green[2], green[1], green[0], 255]), "{grass:?} {green:?}");
}

/// Our short forms of the plants that stand off the middle of their block and of the two sides of the water are written
/// out like what they are short for, in the section they are in.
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
            assert_eq!(sorted(short), sorted(whole), "layer {layer}, section {section}");
        }
    }
    assert_eq!(short.bytes() as u64, u64::from(counts.iter().sum::<u32>()) * FACE_BYTES);

    // The top of the water is seen from under it too: the same corners the other way round.
    let water = &faces(&short, 2)[1];
    let turned = |face: &[Corner; CORNERS]| [face[0], face[3], face[2], face[1]];
    let both = water.iter().filter(|face| water.contains(&turned(face))).count();
    assert!(both >= 9 * 2, "{both} faces of water have two sides");

    // A middle each, on the diagonal of the face, from the lowest corner of the column.
    assert_eq!(short.centers.len() * CORNERS, short.translucent.len());
    let sections = faces(&short, 2);
    let from_corners = sections.iter().enumerate().flat_map(|(section, faces)| {
        faces.iter().map(move |face| {
            let height = [0.0, (section * 16) as f32, 0.0];
            [0, 1, 2].map(|axis| (face[0].position[axis] + face[2].position[axis]) / 2.0 + height[axis])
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
    let height = pool.translucent[0].position[1];
    assert!(pool.translucent.iter().all(|corner| corner.position[1] == height), "not flat");
    // Two sides for each block of water.
    assert_eq!([pool.translucent.len() / CORNERS, pool.centers.len()], [18; 2]);
}

/// Bytes of the corners, of the places of the sections and of the commands: those that the pipelines of the game declare.
#[test]
fn the_card_reads_the_bytes_of_the_game() {
    let Some(table) = table() else { return };
    let corner = [
        ("Position", offset_of!(Corner, position), Component::Float32, 3),
        ("Color", offset_of!(Corner, color), Component::Unorm8, 4),
        ("UV0", offset_of!(Corner, uv), Component::Float32, 2),
        ("UV2", offset_of!(Corner, light), Component::Sint16, 2),
    ];
    let section = [
        ("ChunkPosition", offset_of!(Section, origin), Component::Sint32, 3),
        ("ChunkVisibility", offset_of!(Section, visibility), Component::Float32, 1),
    ];
    let expected = [(0, size_of::<Corner>(), &corner[..]), (1, size_of::<Section>(), &section[..])];
    let expected = expected.map(|(slot, stride, attributes)| {
        let attributes: BTreeSet<_> = attributes
            .iter()
            .map(|(name, offset, component, count)| format!("{name} {offset} {component:?} {count}"))
            .collect();
        // The place changes from one section to the next.
        (slot, stride as u32, slot, attributes)
    });
    let pipelines = pipelines(&table);
    let ours = Stage::ALL.map(|stage| format!("{}_terrain_multidraw", prefix(stage)));
    let others = ["solid", "cutout", "translucent"].map(|layer| format!("{layer}_terrain_multidraw"));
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
        let Some(kind) = in_stages(name) else { continue };
        kinds.insert(kind);
        let blends = pipeline.targets.iter().flatten().any(|target| target.blend.is_some());
        // The stages of these lines are never drawn: only opaque ones use them, which go with the solids.
        assert_eq!(blends, *name != "lines_depth_bias", "{name}");
        assert!(!name.starts_with("oit_"), "{name}");
        for stage in Stage::ALL {
            let instead = format!("{}_{kind}", prefix(stage));
            let instead = pipelines.get(instead.as_str()).unwrap_or_else(|| panic!("{name}: no {instead}"));
            assert_eq!(instead.vertex_buffers, pipeline.vertex_buffers, "{name}, {}", instead.name);
            assert_eq!(instead.topology, pipeline.topology, "{name}, {}", instead.name);
        }
    }
    // Whole images, and what hides the water whatever blends.
    let alone = ["oit_composite", "oit_depth_bounds_cull", "oit_water_mask"];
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
            let held = &packs.terrain.as_ref().expect("terrain").held;
            let of = |part: Part| held[part.index()].is_some();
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
                ["secondary_block_outline", "lines_depth_bias"].map(|name| (Layer::Solid, named(name))).into()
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
        let buffer = self.pages[1].page(rank).and_then(|page| page.order.as_ref()).expect("an order");
        let bytes = crate::render::upload::tests::read(device, queue, buffer);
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
        let mut pages = Pages::new(true);
        assert_eq!((pages.take(&device, 0), pages.bytes()), (None, [0; 2]), "{backend:?}: nothing is made for nothing");
        // More than a buffer of any size holds.
        assert_eq!(pages.take(&device, (1 << PAGE_SHIFT) + 1), None, "{backend:?}");
        // Two of these do not fit in the smallest buffer.
        let faces = (PAGE_BYTES.start / FACE_BYTES) as u32 / 2 + 1;
        let places = [(); 3].map(|()| pages.take(&device, faces).expect("room"));
        assert_eq!(places.map(split), [(0, 0), (1, 0), (2, 0)], "{backend:?}");
        let [held, all] = pages.bytes();
        assert_eq!(held, 3 * u64::from(faces) * (FACE_BYTES + FACE_INDEX_BYTES), "{backend:?}");
        assert!(all >= held, "{backend:?}");
        assert!(pages.pages.iter().flatten().all(|page| page.order.is_some()), "{backend:?}");
        pages.give_back((places[1], faces));
        assert!(pages.page(1).is_none(), "{backend:?}: nothing is in this one");
        // Beside another one, then in the place left free.
        assert_eq!(pages.take(&device, 10).map(split), Some((0, faces)), "{backend:?}");
        assert_eq!(pages.take(&device, faces).map(split), Some((2, faces)), "{backend:?}: the third holds more");
        for place in [(places[0], faces), (split_back(0, faces), 10), (places[2], faces), (split_back(2, faces), faces)]
        {
            pages.give_back(place);
        }
        assert_eq!(pages.bytes(), [0; 2], "{backend:?}");
        assert!(pages.pages.iter().all(Option::is_none), "{backend:?}");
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
        let near = Place { opaque: (split_back(1, 100), 20), translucent: (split_back(0, 7), 6) };
        let far = Place { opaque: (split_back(0, 0), 9), translucent: (split_back(1, 0), 5) };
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

        let command = |faces: u32, first_index: u32, base_vertex: i32, section: u32| Command {
            indices: faces * 6,
            instances: 1,
            first_index,
            base_vertex,
            first_instance: section,
        };
        // Solid: the first buffer, then the second one. The cutout faces of a column follow its solid ones. The indices of
        // the translucent ones are where they are, and count from the first corner of their column.
        let expected = [
            command(9, 0, 0, 2),
            command(12, 0, (100 + 3) * 4, 0),
            command(3, 0, 100 * 4, 1),
            command(5, 0, (100 + 15) * 4, 0),
            command(5, 0, 0, 2),
            command(2, 7 * 6, 7 * 4, 1),
            command(4, (7 + 2) * 6, 7 * 4, 0),
        ];
        assert_eq!(terrain.commands, expected, "{backend:?}");
        let batch = |page: usize, first: u32, count: u32| Batch { page, first, count };
        let batches =
            [vec![batch(0, 0, 1), batch(1, 1, 2)], vec![batch(1, 3, 1)], vec![batch(1, 4, 1), batch(0, 5, 2)]];
        assert_eq!(terrain.batches, batches, "{backend:?}");

        // The fade of a column goes to all its sections.
        let shown = |(x, _): (i32, i32)| if x == 2 { 0.25 } else { 1.0 };
        terrain.send_sections((&queue, &mut up), true, true, shown);
        let section = |origin: [i32; 3], visibility: f32| Section { origin, visibility };
        let expected = [section([32, -48, -16], 0.25), section([32, -64, -16], 0.25), section([48, -48, -64], 1.0)];
        assert_eq!(terrain.sections, expected, "{backend:?}");
        // Once more after the last fade, then no more.
        terrain.send_sections((&queue, &mut up), false, false, |_| 1.0);
        assert!(terrain.sections.iter().all(|section| section.visibility == 1.0), "{backend:?}");
        terrain.send_sections((&queue, &mut up), false, false, |_| 0.5);
        assert!(terrain.sections.iter().all(|section| section.visibility == 1.0), "{backend:?}");
    }
}
