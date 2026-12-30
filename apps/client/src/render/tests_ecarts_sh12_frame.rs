//! Whole frames of the renderer in a hidden window, on Vulkan and on DX12: a world with the sky, the clouds, stone and
//! stained glass, the small things over them, particles, rain and the hand, drawn with the shaders of a pack that changes nothing, then
//! with ours. What `Renderer::render` records, when it draws it and what it gives it are the same, or the images differ.
//! Both are drawn at the same moments: the cracks, that a wrong moment hides or shows too much, are also judged alone.

use std::path::Path;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use rc_data::{Aabb, VersionData};
use rc_mesh::wire::MeshJob;
use rc_packets::entity::AddEntity;
use rc_packets::item::ItemStack;
use rc_world::{Column, Container, LIGHT_BYTES, Section, block_index};
use winit::dpi::PhysicalSize;
use winit::event_loop::EventLoop;
use winit::platform::pump_events::EventLoopExtPumpEvents;

use super::*;
use crate::block_entities::{BlockEntities, Data, Profile};
use crate::block_fx::{BeamVertex, PortalVertex};
use crate::crack::{Cracked, CrackedBlock};
use crate::debug_render::Layer as Trace;
use crate::entities::{Entities, Entity};
use crate::entity_render::{BlockFrame, ShadowWorld};
use crate::leash::{Rope, geometry};
use crate::nametag::NameRef;
use crate::pack_shaders::entities::LIKE_OURS;
use crate::pack_shaders::pipelines::PackShaders;
use crate::pack_shaders::post_chain::PackEffects;
use crate::pack_shaders::tests::{installed, witness_pack};
use crate::particles::{Kind, Options, ParticleCull, Particles, TickWorld};
use crate::render::FrameVisibility;
use crate::render::surface::real_surface_tests::{APIS, HiddenWindows, with_hidden_windows};
use crate::render::translucent_sort::{eye_in_column, translucent_order};
use crate::render::{RendererAssets, gpu_formats};
use crate::resources::Loaded;
use crate::sky::{CloudFrame, SkyFrame};
use crate::weather_render::{Frame as RainFrame, Inst as RainColumn, WallFrame, WallVert};

const SIZE: (u32, u32) = (480, 320);
const EYE: [f64; 3] = [-5.3, 20.6, 7.7];
const YAW: f32 = -20.0;
const PITCH: f32 = -4.0;
/// Sections of the world, from height 0, and columns on each side of the one of the eyes.
const SECTIONS: i32 = 4;
const COLUMNS: i32 = 3;

/// What a frame shows beside the terrain. Each of them can be left out.
const THINGS: [&str; 30] = [
    "sky",
    "clouds",
    "border",
    "cracks of stone",
    "cracks of glass",
    "cracks of a chest",
    "cracks of a banner",
    "cracks of a head",
    "leash",
    "outline",
    "traces",
    "faces",
    "traces in front",
    "lightning",
    "slime",
    "boat",
    "name",
    "name of a sneaker",
    "portals",
    "beams",
    "crosshair",
    "hand",
    "smoke",
    "shards of blocks",
    "shards of items",
    "shriek",
    "vibration",
    "upright particles",
    "rain",
    "snow",
];

/// Under which conditions the same things are seen.
#[derive(Clone, Copy)]
struct View {
    name: &'static str,
    /// Where the fog of the terrain starts and ends.
    fog: [f32; 2],
    end: bool,
    late_outline: bool,
    improved_transparency: bool,
    high_contrast: bool,
    daylight: f32,
}

const DAY: View = View {
    name: "day",
    fog: [40.0, 60.0],
    end: false,
    late_outline: false,
    improved_transparency: false,
    high_contrast: false,
    daylight: 1.0,
};

const VIEWS: [View; 5] = [
    DAY,
    View { name: "thick fog", fog: [1.0, 14.0], late_outline: true, daylight: 0.7, ..DAY },
    View { name: "End", end: true, daylight: 0.8, ..DAY },
    View { name: "improved transparency", improved_transparency: true, daylight: 0.9, ..DAY },
    View { name: "improved, high contrast", improved_transparency: true, high_contrast: true, ..DAY },
];

impl View {
    fn env(&self, shows: &dyn Fn(&str) -> bool) -> FrameEnv {
        let [env_start, env_end] = self.fog;
        let fog = rc_env::Fog {
            color: [0.7, 0.8, 0.9, 1.0],
            env_start,
            env_end,
            render_start: 40.0,
            render_end: 60.0,
            sky_end: 200.0,
            cloud_end: 300.0,
        };
        let clouds = CloudFrame {
            color: [1.0, 0.9, 0.8, 0.8],
            height: 40.33,
            game_time: 4321,
            pt: 0.25,
            range_chunks: 16,
            cloud_end: fog.cloud_end,
            flat: false,
        };
        let bodies = SkyFrame {
            end: (self.end && shows("sky")).then_some((0.5, 40.0, 10.0)),
            sun_deg: 60.0,
            moon_deg: 240.0,
            star_deg: 30.0,
            star_brightness: 0.4,
            rain: 0.0,
            moon_phase: 2,
            sunrise: [1.0, 0.5, 0.2, 0.7],
            clouds: shows("clouds").then_some(clouds),
        };
        FrameEnv {
            fog,
            sky: [0.3, 0.5, 1.0, 1.0],
            dome: !self.end && shows("sky"),
            disc: false,
            occluder: None,
            bodies,
            far: 512.0,
            render_distance: COLUMNS,
            fluid: false,
        }
    }

    fn light(&self) -> rc_env::LightmapInput {
        rc_env::LightmapInput {
            sky_factor: self.daylight,
            sky_color: [1.0; 4],
            block_tint: [1.0, 0.85, 0.6, 1.0],
            ambient: [0.04, 0.04, 0.04, 1.0],
            night_vision_color: [0.6, 0.6, 0.65, 1.0],
            night_vision: 0.0,
            block_factor: 1.4,
            brightness: 0.5,
            boss_darken: 0.0,
            darkness: 0.0,
        }
    }
}

/// The blocks of the world: a floor, a tower that hides the sky, and a pane in front of small things.
struct Blocks {
    stone: u32,
    glass: u32,
    water: u32,
    /// What there is of the pane.
    pane: Pane,
}

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Glass,
    /// With water in front of a half of it.
    GlassAndWater,
    Nothing,
}

impl Blocks {
    fn of(data: &VersionData) -> Blocks {
        let state = |name: &str| data.blocks.iter().find(|b| b.name == name).expect(name).first_state;
        let [stone, glass, water] =
            ["stone", "red_stained_glass", "water"].map(|name| state(&format!("minecraft:{name}")));
        Blocks { stone, glass, water, pane: Pane::Glass }
    }

    fn at(&self, [x, y, z]: [i32; 3]) -> u32 {
        if y == 15 && (-5..=-3).contains(&x) && (17..=19).contains(&z) {
            return self.water;
        }
        let tower = (-8..=-6).contains(&x) && (22..=24).contains(&z) && y <= 36;
        let pane = |at: i32| (-1..=2).contains(&x) && z == at && y <= 26;
        match self.pane {
            _ if y < 16 || tower => self.stone,
            Pane::Glass | Pane::GlassAndWater if pane(14) => self.glass,
            Pane::GlassAndWater if pane(13) && y <= 21 => self.water,
            _ => 0,
        }
    }

    fn column(&self, x: i32, z: i32, direct_bits: u8) -> Column {
        let section = |section: i32| {
            let mut states = vec![0; 4096];
            for (bx, y, bz) in (0..4096).map(|i| (i & 15, i >> 8, i >> 4 & 15)) {
                states[block_index(bx as usize, y as usize, bz as usize)] =
                    self.at([x * 16 + bx, section * 16 + y, z * 16 + bz]);
            }
            Section {
                non_empty: states.iter().filter(|state| **state != 0).count() as i16,
                blocks: Container::pack(&states, 4, 8, direct_bits),
                biomes: Container::pack(&[0; 4096], 1, 8, 6),
            }
        };
        let layers = SECTIONS as usize + 2;
        Column {
            x,
            z,
            sections: (0..SECTIONS).map(section).collect(),
            sky_light: vec![Some(Arc::new([0xff; LIGHT_BYTES])); layers].into(),
            block_light: vec![Some(Arc::new([0x33; LIGHT_BYTES])); layers].into(),
            heightmaps: Vec::new(),
        }
    }
}

fn entity(data: &VersionData, name: &str, pos: [f64; 3]) -> Entity {
    let type_names = data.registry("minecraft:entity_type").expect("entities").entries.clone();
    let kind = type_names.iter().position(|kind| kind == name).expect(name) as i32;
    let mut all = Entities { type_names, ..Default::default() };
    let add =
        AddEntity { id: 7, uuid: 1007, kind, pos, velocity: [0.0; 3], pitch: 0.0, yaw: 0.0, head_yaw: 0.0, data: 0 };
    all.apply(rc_client::EntityEvent::Add(Box::new(add)));
    all.map.remove(&7).expect(name)
}

/// What a pack draws and what it lays over the image.
type OfAPack = (PackShaders, PackEffects);

struct Stage {
    r: Renderer,
    data: Arc<VersionData>,
    models: Arc<rc_assets::BlockModels>,
    blocks: Blocks,
    tables: Arc<rc_mesh::blocks::Tables>,
    palette: rc_mesh::blocks::BiomePalette,
    particles: Particles,
    phys: rc_physics::Tables,
    image: std::path::PathBuf,
}

impl Stage {
    fn new(window: Arc<winit::window::Window>, gpu: crate::gpu_backend::GpuContext, folder: &Path) -> (Stage, OfAPack) {
        let data = Arc::new(rc_data::load_or_prepare(rc_data::game::VERSION, |_| {}).expect("game data"));
        let lang = crate::resources::LanguageToLoad { code: "en_us", in_use: None };
        let packs = [folder.to_owned()];
        let atlases = crate::pack_shaders::atlas::settings(&Default::default(), 8192);
        let options = crate::resources::LoadOptions { lang, atlases, reload: crate::pack_shaders::USUAL };
        let loaded =
            crate::resources::load(&data, &packs, &options, &Default::default(), &mut |_| {}).expect("resources");
        let Loaded {
            assets,
            models,
            textures,
            tables,
            colormaps,
            sky_assets,
            gui_assets,
            entity_textures,
            particle_assets,
            weather_images,
            pack_shaders,
            pack_images,
            ..
        } = loaded;
        assert!(gpu_formats() == crate::render::GpuFormats::of_tables(&tables), "formats of the game's blocks");
        let renderer_assets = RendererAssets {
            models: &models,
            textures: &textures,
            sky: &sky_assets,
            gui: gui_assets,
            entities: Some((data.clone(), entity_textures, Default::default())),
            tables: &tables,
        };
        let mut r = Renderer::new(window, gpu, renderer_assets, &mut || {});
        assert_eq!((r.config.width, r.config.height), SIZE);
        assert!(r.can_capture, "the frames can be read");
        r.weather.set_images(weather_images);
        r.load_block_fx(&assets);
        let cracks: Vec<_> = (0..20)
            .map(|i| if i < 10 { format!("destroy_stage_{i}") } else { format!("destroy_oit_stage_{}", i - 10) })
            .map(|name| rc_assets::texture::load(&assets, &format!("minecraft:block/{name}")).expect("cracks"))
            .collect();
        r.cracks.load(&r.queue, &cracks);

        let blocks = Blocks::of(&data);
        let palette = rc_mesh::blocks::biome_palette(&data.world_types(), &colormaps, &["minecraft:plains".to_owned()]);
        r.fade_secs = 0.0;
        // As the time of the portals below.
        r.post_time = (996, 0.0);
        r.view.fov = 74.0;
        r.view.cull_fov = 90.0;
        r.view.hud_fov = 60.0;
        r.view.tilt = Mat4::from_translation(Vec3::new(0.05, -0.04, 0.0)) * Mat4::from_rotation_z(0.05);
        r.distort = Mat4::from_rotation_x(0.03) * Mat4::from_scale(Vec3::new(1.1, 1.0, 1.0));
        let left_out = r.load_pack_shaders(pack_shaders.as_deref(), pack_images, &assets, &tables);
        assert!(left_out.is_empty(), "{left_out:?}");
        let effects = PackEffects::new(pack_shaders.expect("a pack"), assets).expect("effects of the pack");
        let packs = (r.pack_shaders.take().expect("shaders of the pack"), effects);
        let (particles, phys) = (Particles::new(particle_assets, &data), rc_physics::Tables::new(&data));
        let image = folder.join("frame.bmp");
        let mut stage = Stage { r, data, models, blocks, tables, palette, particles, phys, image };
        stage.build(Pane::Glass);
        (stage, packs)
    }

    /// Draws with this pack from now on, or with ours: the terrain is sent again for them. Gives the pack in use before.
    fn draw_with(&mut self, packs: Option<OfAPack>) -> Option<OfAPack> {
        let columns: Vec<_> = self.r.columns.keys().copied().collect();
        columns.iter().for_each(|(x, z)| self.r.remove(*x, *z));
        let (shaders, effects) = packs.unzip();
        let before = std::mem::replace(&mut self.r.pack_shaders, shaders);
        let before = before.zip(std::mem::replace(&mut self.r.pack_effects, effects));
        self.build(self.blocks.pane);
        before
    }

    /// Builds the world, again if there is one.
    fn build(&mut self, pane: Pane) {
        self.blocks.pane = pane;
        let direct_bits = (u32::BITS - (self.data.states.len() as u32 - 1).leading_zeros()) as u8;
        let (x0, z0) = (EYE[0].floor() as i32 >> 4, EYE[2].floor() as i32 >> 4);
        let near = |at: i32| at - COLUMNS..=at + COLUMNS;
        let columns: std::collections::BTreeMap<_, _> = near(x0)
            .flat_map(|x| near(z0).map(move |z| (x, z)))
            .map(|(x, z)| ((x, z), Arc::new(self.blocks.column(x, z, direct_bits))))
            .collect();
        for column in columns.values() {
            let job = MeshJob::gather(column.clone(), 1, |x, z| columns.get(&(x, z)).cloned());
            self.r.upload(&rc_mesh::blocks::mesh(&job, &self.tables, &self.palette, 0), None, None);
        }
    }

    fn show(&mut self, view: &View, shows: &dyn Fn(&str) -> bool) {
        let r = &mut self.r;
        r.improved_transparency = view.improved_transparency;
        r.gui.begin(SIZE.0, SIZE.1);
        let (origin, eye, _) = crate::camera::view_matrix(EYE, YAW, PITCH);
        let (right, up, look) = crate::camera::axes(YAW, PITCH);
        // So many blocks to the right of the eyes, above them and in front of them.
        let at = |x: f32, y: f32, z: f32| eye + right * x + up * y + look * z;
        let world =
            |p: Vec3| [f64::from(p.x) + f64::from(origin[0]), f64::from(p.y), f64::from(p.z) + f64::from(origin[1])];
        // The two triangles of a rectangle that faces the eyes.
        let rectangle = |x: f32, y: f32, z: f32, [w, h]: [f32; 2]| {
            let corners = [at(x, y, z), at(x + w, y, z), at(x + w, y + h, z), at(x, y + h, z)];
            [0, 1, 2, 0, 2, 3].map(|i| corners[i].to_array())
        };

        let seen = [
            ("lightning", "minecraft:lightning_bolt", world(at(3.6, -3.0, 9.0))),
            ("slime", "minecraft:slime", world(at(-5.4, 0.4, 7.0))),
            // On the pond: it hides the water inside.
            ("boat", "minecraft:oak_boat", [-3.4, 15.6, 18.5]),
        ];
        let seen = seen.map(|(thing, kind, pos)| (thing, entity(&self.data, kind, pos)));
        let seen: Vec<_> = seen.iter().filter(|(thing, _)| shows(thing)).map(|(_, entity)| entity).collect();
        let entities = r.entities.as_mut().expect("entities");
        let items = &r.gui.items.as_ref().expect("items").models;
        let around = ShadowWorld {
            state: &|_, _, _| 0,
            brightness: &|_, _, _| 15,
            ambient: 0.0,
            biome_tints: &|_, _, _| [0xff_ffff; 4],
            piglins_zombify: &|_| false,
        };
        let everything = FrameVisibility::everything();
        entities.prepare(seen.into_iter(), 0.0, origin, EYE, &|_, _, _| (3, 15), &everything, Some(items), &around);
        // A chest, a banner and a head, in front of the rest.
        let state = |name: &str| self.data.blocks.iter().find(|b| b.name == name).expect(name).default_state;
        let placed = [
            ("cracks of a chest", "minecraft:chest", at(-3.4, -2.4, 5.0)),
            ("cracks of a banner", "minecraft:blue_banner", at(4.9, 0.3, 6.0)),
            ("cracks of a head", "minecraft:player_head", at(4.0, -2.3, 5.0)),
        ]
        .map(|(thing, name, p)| (thing, state(name), world(p).map(|c| c.floor() as i32)));
        let mut in_blocks = BlockEntities::new(self.data.clone());
        for (_, state, pos) in placed {
            in_blocks.on_block_change(pos, 0, state);
        }
        in_blocks.fill_placed(placed[1].2, Data::Banner(vec![("entity/banner/stripe_center".to_owned(), 4)]));
        // Of somebody: its image may blend.
        let owner = Profile { uuid: Some(7), name: None, textures: None, patch_texture: None };
        in_blocks.fill_placed(placed[2].2, Data::Skull(Some(Box::new(owner))));
        let cracked = placed.into_iter().filter(|(thing, ..)| shows(thing));
        let cracked: Vec<_> = cracked.map(|(_, state, pos)| CrackedBlock { pos, state, stage: 9 }).collect();
        let around = BlockFrame {
            pt: 0.0,
            origin,
            cam: EYE,
            game_time: 0,
            min_y: 0,
            light: &|_, _, _| (3, 15),
            visible: &everything,
            items: None,
            render_distance: COLUMNS,
            top: SECTIONS * 16,
            state: &|_, _, _| 0,
            viewer: EYE,
            scoping: false,
            scoped_view: false,
            biome_tints: &|_, _, _| [0xff_ffff; 4],
            cracked: &cracked,
        };
        entities.push_block_entities(&in_blocks, &around);
        assert_eq!(entities.blocks.drawn, placed.len());
        let mut model_faces = Vec::new();
        entities.crumbling_faces(&mut model_faces);

        let fx = &mut entities.blocks.fx;
        fx.clear();
        fx.time = 0.0415;
        if shows("portals") {
            for (x, layers) in [(-0.9, 15), (0.5, 16)] {
                let corners = rectangle(x, -2.6, 7.0, [1.2, 0.9]);
                fx.portals.extend(corners.map(|pos| PortalVertex { pos, layers }));
            }
        }
        if shows("beams") {
            let mut beam = |x: f32, y: f32, z: f32, size: [f32; 2], color: u32, tex: u32| {
                let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 4.0], [0.0, 0.0], [1.0, 4.0], [0.0, 4.0]];
                let vertices = rectangle(x, y, z, size).into_iter().zip(uv);
                let list = if color >> 24 == 0xff { &mut fx.beams } else { &mut fx.halos };
                list.extend(vertices.map(|(pos, uv)| BeamVertex { pos, uv, color, tex }));
            };
            beam(2.7, -2.0, 7.0, [0.4, 4.0], 0xff40_c0ff, 0);
            beam(2.4, -2.0, 6.9, [1.0, 4.0], 0x50ff_ffff, 0);
        }
        r.view.hand = shows("hand");
        if shows("hand") {
            let turned = Mat4::from_rotation_y(0.6) * Mat4::from_rotation_x(0.4);
            let held = Mat4::from_translation(at(0.08, 0.05, 0.7)) * turned * Mat4::from_scale(Vec3::splat(0.4));
            let registry = self.data.registry("minecraft:item").expect("items");
            let gold = registry.entries.iter().position(|name| name == "minecraft:gold_block").expect("gold") as i32;
            let stack = ItemStack { item: gold, count: 1, added: Vec::new(), removed: Vec::new() };
            let light = (3 * 16) | ((15 * 16) << 8);
            assert!(entities.push_stack(items, &stack, Some(crate::totem_anim::FIXED), None, held, light));
        }

        let Blocks { stone, glass, .. } = self.blocks;
        let mut cracked = Vec::new();
        if shows("cracks of stone") {
            cracked.extend([[-3, 15, 15], [-4, 15, 14], [-7, 21, 22]].map(|pos| CrackedBlock {
                pos,
                state: stone,
                stage: 9,
            }));
        }
        if shows("cracks of glass") {
            cracked.extend([[0, 20, 14], [1, 22, 14]].map(|pos| CrackedBlock { pos, state: glass, stage: 8 }));
        }
        r.cracks.set_blocks(&self.models, &self.data, Cracked { blocks: &cracked, model_faces: &model_faces }, origin);

        r.begin_world_texts();
        r.tags.begin(right, up);
        let names = [("name", false, at(-1.6, 2.6, 7.0)), ("name of a sneaker", true, at(-0.3, 3.4, 6.0))];
        for (id, (name, sneaks, place)) in (0..).zip(names).filter(|(_, (thing, ..))| shows(thing)) {
            let chars = |_: &rc_text::Lang| rc_text::styled_chars_str(name);
            let queue = r.queue.clone();
            r.tags.push(&mut r.gui, &queue, id, NameRef::Text(name), chars, place, sneaks, (3, 15));
        }

        r.leash.verts.clear();
        if shows("leash") {
            let rope = Rope { start: world(at(-4.5, 2.2, 10.5)), end: world(at(0.6, 1.2, 6.0)), sag: true };
            geometry(&rope, [(15, 15), (3, 12)], origin, &mut r.leash.verts);
        }

        let block = [Aabb { min: [0.0; 3], max: [1.0; 3] }];
        let corner = at(-2.2, -1.4, 9.5).to_array();
        r.outline.high_contrast = view.high_contrast;
        r.outline.set(shows("outline").then_some((0, &block[..], corner, view.late_outline)));

        let debug = &mut r.debug_lines;
        debug.clear();
        debug.clip = Some((eye.to_array(), look.to_array()));
        let cube = |min: Vec3, size: f32| (min.to_array(), (min + size).to_array());
        if shows("traces") {
            let (min, max) = cube(at(1.6, 1.0, 7.0), 1.2);
            debug.cuboid(Trace::Depth, min, max, 0xffff_3030, 2.0);
            let (min, max) = cube(at(1.0, -1.2, 6.0), 0.9);
            debug.cuboid(Trace::Depth, min, max, 0x80ff_ff30, 3.0);
            debug.string(at(-1.0, 1.5, 4.0).to_array(), at(1.0, 1.7, 5.0).to_array(), 2.5);
            for i in 0..40 {
                debug.point(Trace::Depth, at(-1.0 + i as f32 * 0.05, -2.5, 5.0).to_array(), 0xffff_8000, 1.0);
            }
        }
        if shows("faces") {
            let (min, max) = cube(at(0.0, 1.9, 6.0), 0.9);
            debug.filled_cuboid(min, max, 0x6030_c0c0);
        }
        if shows("traces in front") {
            debug.line(Trace::Front, at(-3.0, -1.2, 6.0).to_array(), at(3.0, 1.4, 6.0).to_array(), 0xff30_ff30, 3.0);
            // Behind the tower.
            debug.line(Trace::Front, at(3.0, 2.0, 30.0).to_array(), at(14.0, 6.0, 30.0).to_array(), 0x8030_30ff, 5.0);
        }
        if shows("crosshair") {
            debug.add_crosshair(YAW, PITCH, 12);
        }

        let wall = &mut r.weather.wall;
        wall.order.clear();
        if shows("border") {
            for (side, x) in [(1, -9.0), (0, 1.0)] {
                let uv = [[0.0, 5.0], [5.0, 5.0], [5.0, 0.0], [0.0, 5.0], [5.0, 0.0], [0.0, 0.0]];
                let corners = rectangle(x, -8.0, 18.0, [10.0, 24.0]);
                for (i, (pos, uv)) in corners.into_iter().zip(uv).enumerate() {
                    wall.verts[side * 6 + i] = WallVert { pos, uv };
                }
                wall.order.push(side as u32);
            }
            wall.dirty = true;
            wall.frame = WallFrame { off: [0.0, 0.0, 0.3, 0.0], color: [0.25, 0.8, 1.0, 0.6] };
        }

        let mut born = Vec::new();
        let mut spawn = |thing: &str, options: Options, age: i32, places: &[(Kind, [f32; 3])]| {
            if shows(thing) {
                born.extend(places.iter().map(|(kind, [x, y, z])| (*kind, options, world(at(*x, *y, *z)), age)));
            }
        };
        let plain = Options::default;
        // Opaque, more or less so without blending, and blended.
        for (i, kind) in [Kind::LargeSmoke, Kind::Flame, Kind::Dolphin, Kind::Cloud].into_iter().enumerate() {
            let (x, y) = (-2.9 + 0.25 * i as f32, 0.3 + 0.2 * i as f32);
            spawn("smoke", plain(), 2, &[(kind, [x, y, 3.0]), (kind, [x + 0.5, y, 3.2])]);
        }
        let tnt = state("minecraft:tnt");
        let shards = [0, 1, 2, 3].map(|i| (Kind::Block, [2.0 + 0.2 * i as f32, -1.2 + 0.1 * i as f32, 3.0]));
        spawn("shards of blocks", Options { state: tnt, ..plain() }, 1, &shards);
        let shards = shards.map(|(kind, [x, y, z])| (kind, [x, y + 0.25, z]));
        spawn("shards of blocks", Options { state: glass, ..plain() }, 1, &shards);
        let registry = &self.data.registry("minecraft:item").expect("items").entries;
        let gold = registry.iter().position(|name| name == "minecraft:gold_ingot").expect("gold") as i32;
        let shards = shards.map(|(_, [x, y, z])| (Kind::Item, [x, y + 2.3, z]));
        spawn("shards of items", Options { item: gold, ..plain() }, 1, &shards);
        let barrier = Options { state: state("minecraft:barrier"), ..plain() };
        spawn("shards of items", barrier, 1, &[(Kind::BlockMarker, [2.9, 1.9, 4.0])]);
        // Each orientation; what is upright, far from the middle.
        spawn("shriek", plain(), 15, &[(Kind::Shriek, [-2.4, -1.6, 4.0])]);
        let upright = [[-3.0, -0.6, 3.0], [2.9, 0.4, 3.0]].map(|p| (Kind::TrialDetection, p));
        spawn("upright particles", plain(), 5, &upright);
        let goal = world(at(-3.0, 6.0, 1.0)).map(|c| c.floor() as i32);
        let signal = Options { vib: Some((rc_packets::entity::VibDest::Block(goal), 20)), ..plain() };
        spawn("vibration", signal, 3, &[(Kind::Vibration, [-1.8, -1.0, 3.0])]);
        self.particles.show_only(&born);
        let grid = rc_world::ChunkGrid::new(2);
        let around = TickWorld { grid: &grid, min_y: 0, height: 64, phys: &self.phys, player: None, scope: None };
        let cull = ParticleCull::LikeEntities(&everything);
        self.particles.prepare(&mut r.particles, &around, EYE, YAW, PITCH, 0.9, cull);

        let weather = &mut r.weather;
        weather.insts.clear();
        let mut counts = [0; 2];
        for (kind, thing, x, p) in [(0, "rain", -1.2, [3.4, 117.0, 0.0, 0.0]), (1, "snow", 1.4, [0.3, 0.5, 0.7, -0.4])]
        {
            for z in [3.0, 4.5, 6.0].into_iter().filter(|_| shows(thing)) {
                let [middle, half] = [at(x, 0.0, z), right * 0.5];
                let pos = [middle.x, middle.z, middle.y - 7.5, middle.y + 7.25];
                let light = (3 * 16) | ((15 * 16) << 8);
                weather.insts.push(RainColumn { pos, half: [half.x, half.z], p, light, kind });
                counts[kind as usize] += 1;
            }
        }
        weather.counts = (counts[0], counts[1]);
        weather.frame = RainFrame { ticks: [12_345, 12_345 & 511, 0, 0], f: [0.9, 0.9, 100.0, 0.0] };
        weather.dirty = true;
    }

    /// The image of the very next frame.
    fn frame(&mut self, env: &FrameEnv) -> Vec<u8> {
        self.r.request_capture(self.image.clone());
        let started = Instant::now();
        while !self.r.render(EYE, YAW, PITCH, 0, SECTIONS * 16, env) {
            assert!(started.elapsed() < Duration::from_secs(120), "two minutes without an image of the surface");
        }
        let file = std::fs::read(&self.image).expect("capture");
        assert_eq!(file.len(), 54 + (SIZE.0 * SIZE.1 * 4) as usize);
        file[54..].to_vec()
    }

    /// What the terrain takes on the card, by our buffers and by those of the packs.
    fn terrain_bytes(&self) -> [u64; 2] {
        let of_packs = self.r.pack_shaders.as_ref().and_then(|packs| packs.terrain.as_ref());
        let of_packs = of_packs.map_or(0, |terrain| terrain.bytes()[1]);
        [self.r.vram().0 - of_packs, of_packs]
    }

    /// Terrain drawn, of the one within reach.
    fn sections(&self) -> (usize, usize) {
        (self.r.drawn_sections.sections(&self.r.reached).len(), self.r.reached.len())
    }
}

/// The glass and the water in front go over the cracks of the glass, so these show less than on what is behind: by as
/// much as what is behind shows less.
fn glass_goes_over_its_cracks(stage: &mut Stage, api: &str) {
    let env = |blue: f32| {
        let mut env = DAY.env(&|thing| thing == "sky");
        env.sky = [0.3, 0.5, blue, 1.0];
        env.fog.color = [0.7, 0.8, blue, 1.0];
        env
    };
    let image = |stage: &mut Stage, blue: f32, cracks: bool| {
        stage.show(&DAY, &|thing| cracks && thing == "cracks of glass");
        stage.frame(&env(blue))
    };
    // Behind the pane, the same with its cracks, and behind the pane with another blue: without it, then with it.
    let [behind, seen] = [Pane::Nothing, Pane::GlassAndWater].map(|pane| {
        stage.build(pane);
        for _ in 0..3 {
            // Where to look for the terrain is found on this very frame, and not in the background.
            stage.r.reached_sight_limit = -1.0;
            image(stage, 0.9, false);
        }
        [(0.9, false), (0.9, true), (0.2, false)].map(|(blue, cracks)| image(stage, blue, cracks))
    });
    stage.build(Pane::Glass);
    // Cracked: behind the glass alone, behind the water too.
    let (mut judged, mut cracked, mut wrong) = (0, [0; 2], 0);
    const BLUE: usize = 0;
    for i in (0..behind[0].len()).step_by(4) {
        let at = |images: &[Vec<u8>; 3], which: usize, channel: usize| f32::from(images[which][i + channel]);
        let step = at(&behind, 0, BLUE) - at(&behind, 2, BLUE);
        // Where the sky is behind.
        if step < 100.0 {
            continue;
        }
        let through = (at(&seen, 0, BLUE) - at(&seen, 2, BLUE)) / step;
        if through > 0.9 {
            continue;
        }
        judged += 1;
        let changes = [0, 1, 2].map(|c| at(&behind, 1, c) - at(&behind, 0, c));
        cracked[usize::from(through < 0.3)] += usize::from(changes.iter().any(|change| change.abs() > 40.0));
        let far = |c: usize| (at(&seen, 1, c) - at(&seen, 0, c) - through * changes[c]).abs() > 5.0;
        wrong += usize::from((0..3).any(far));
    }
    eprintln!("{api}: {judged} pixels of the pane, {cracked:?} cracked, {wrong} wrong");
    assert!(cracked.iter().all(|pixels| *pixels > 100), "{api}: {cracked:?}");
    assert_eq!(wrong, 0, "{api}");
}

/// The eyes go to the other side of the glass, of the water before it and of the flat pool: their faces are drawn in
/// another order at once, from the farthest to the nearest.
fn faces_follow_the_eyes(stage: &mut Stage, api: &str) {
    stage.build(Pane::GlassAndWater);
    stage.show(&DAY, &|_| false);
    let env = DAY.env(&|_| false);
    let orders = [EYE, [3.5, 20.6, 20.5]].map(|eye| {
        let started = Instant::now();
        while !stage.r.render(eye, YAW, PITCH, 0, SECTIONS * 16, &env) {
            assert!(started.elapsed() < Duration::from_secs(120), "two minutes without an image of the surface");
        }
        let r = &stage.r;
        let terrain = r.pack_shaders.as_ref().and_then(|packs| packs.terrain.as_ref()).expect("terrain of the pack");
        let mut orders = std::collections::BTreeMap::new();
        for (key, column) in r.columns.iter().filter(|(_, column)| !column.trans_centers.is_empty()) {
            let found = terrain.order_on_card(&r.device, &r.queue, column.in_pack.expect("a place"));
            let from = Some(eye_in_column(eye, *key, 0));
            let expected = translucent_order(&column.trans_centers, &column.trans_starts, from, 0);
            assert_eq!(found, expected, "{api}, column {key:?} from {eye:?}");
            orders.insert(*key, found);
        }
        orders
    });
    // The pane is in two columns, the pool alone in the third one.
    assert_eq!(orders[0].keys().copied().collect::<Vec<_>>(), [(-1, 0), (-1, 1), (0, 0)], "{api}");
    assert!(orders[0].iter().all(|(key, order)| orders[1][key] != *order), "{api}: nothing moved");
}

/// The filtering of the terrain changes on the very next frame, while the player is still choosing.
fn the_filtering_follows_the_player(stage: &mut Stage, api: &str) {
    stage.show(&DAY, &|_| false);
    let images = [1, 8, 1].map(|anisotropy| {
        stage.r.set_atlas_sampler(4, anisotropy);
        stage.frame(&DAY.env(&|_| false))
    });
    let changed = [&images[1], &images[2]].map(|image| unlike(&images[0], image, 8));
    eprintln!("{api}: {changed:?} pixels changed by the filtering, then without it again");
    assert!(changed[0] > 100 && changed[1] == 0, "{api}: {changed:?}");
}

/// Pixels whose colours differ by more than `step`.
fn unlike(a: &[u8], b: &[u8], step: u8) -> usize {
    unlike_pixels(a, b, step).filter(|unlike| *unlike).count()
}

fn unlike_pixels(a: &[u8], b: &[u8], step: u8) -> impl Iterator<Item = bool> {
    let pairs = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
    pairs.map(move |(a, b)| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > step))
}

/// Every thing is seen in every view, those hidden by thick fog excepted, and the pack draws the frames we draw. The
/// first frame of the pack in a view is the one compared: what it needs is there in time.
#[test]
fn a_pack_that_changes_nothing_draws_our_frames() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "frames");
    crate::render::upload::tests::gpu_serial();
    with_hidden_windows(move |event_loop, windows| compare(event_loop, windows, &folder));
}

fn compare(event_loop: &mut EventLoop<()>, windows: &mut HiddenWindows, folder: &Path) {
    for (index, (api, backends)) in APIS.into_iter().enumerate() {
        let window = windows.0[index].clone();
        let _ = window.request_inner_size(PhysicalSize::new(SIZE.0, SIZE.1));
        let _ = event_loop.pump_app_events(Some(Duration::ZERO), windows);
        let gpu = crate::gpu_backend::open_on_one_api(&window, backends);
        let Some(gpu) = rc_testdata::need(gpu, &format!("hardware {api} adapter")) else { continue };
        let (mut stage, packs) = Stage::new(window, gpu, folder);
        let mut packs = Some(packs);
        let mut wrong = Vec::new();
        // With nothing sent yet, with ours, then with those of the pack.
        let of_ours = stage.terrain_bytes();
        let improves = stage.r.oit_ok;
        for view in VIEWS.iter().filter(|view| improves || !view.improved_transparency) {
            let light = view.light();
            let ours = rc_env::lightmap(&light);
            stage.r.set_lightmap(light, &ours);
            let all: &dyn Fn(&str) -> bool = &|_| true;
            stage.show(view, all);
            // The terrain appears on the second frame of a renderer.
            stage.frame(&view.env(all));
            let expected = stage.frame(&view.env(all));
            let nothing: &dyn Fn(&str) -> bool = &|_| false;
            stage.show(view, nothing);
            let expected_blocks = stage.frame(&view.env(nothing));
            for left_out in THINGS {
                let shows = |thing: &str| thing != left_out;
                stage.show(view, &shows);
                let shown = unlike(&expected, &stage.frame(&view.env(&shows)), 8);
                eprintln!("{api}, {}, {left_out}: {shown} pixels show it", view.name);
                if shown < 40 {
                    wrong.push(format!("{}: {left_out} is not seen", view.name));
                }
            }
            // Nothing that shows through the fog: where we draw, it then hides sections.
            let through_the_fog = ["sky", "clouds", "border", "cracks of stone", "faces", "traces", "lightning"];
            let of_the_fog = |thing: &str| !through_the_fog.contains(&thing);
            stage.show(view, &of_the_fog);
            stage.frame(&view.env(&of_the_fog));
            let (drawn, reached) = stage.sections();
            eprintln!("{api}, {}: {drawn} sections drawn of {reached}", view.name);
            // The points of the traces have no fog: they show in front of the farthest section.
            let with_points = |thing: &str| of_the_fog(thing) || thing == "traces";
            stage.show(view, &with_points);
            stage.frame(&view.env(&with_points));
            assert_eq!(stage.sections(), (reached, reached), "{api}, {}: the points", view.name);

            // Dark, until the pack draws the light.
            stage.r.set_lightmap(light, &[0; 16 * 16 * 4]);
            stage.draw_with(packs.take());
            stage.r.set_lightmap(light, &ours);
            stage.show(view, all);
            // Our slime does not sort its faces.
            LIKE_OURS.set(true);
            let found = stage.frame(&view.env(all));
            LIKE_OURS.set(false);
            stage.show(view, nothing);
            let blocks = stage.frame(&view.env(nothing));

            if view.improved_transparency {
                let copies = &stage.r.oit.as_ref().expect("improved transparency").copies_of_packs;
                assert!(copies.cull.is_some() && copies.composite.is_some(), "{api}");
            }
            let [ours_now, of_packs_now] = stage.terrain_bytes();
            assert!(ours_now < of_ours[0] && of_packs_now > 0, "{api}: {of_ours:?}, then {ours_now}, {of_packs_now}");
            stage.show(view, &of_the_fog);
            stage.frame(&view.env(&of_the_fog));
            let (of_packs, _) = stage.sections();
            // Those that have stages of that transparency too.
            for family in pipelines::DRAWN {
                assert!(stage.r.drawn_by_packs(*family), "{api}, {}: {family:?}", view.name);
            }
            let hides_water = stage.r.pack_shaders.as_ref().map(|p| p.draws.len(Family::Entities, Layer::Last));
            assert_eq!(hides_water, Some(1), "{api}, {}: the inside of the boat", view.name);
            packs = stage.draw_with(None);
            assert_eq!(stage.terrain_bytes(), of_ours, "{api}: ours again");
            let left = packs.as_ref().and_then(|(packs, _)| packs.terrain.as_ref()).expect("terrain").bytes();
            assert_eq!(left, [0; 2], "{api}");
            // Up to 3 levels apart on the banner, whose patterns are blended one over the other, and up to 16 on the edges
            // of the texels of the blocks: ours are drawn from images enlarged to the size of the largest ones. These are
            // where the blocks alone are not alike either.
            let (far, near) = (unlike(&found, &expected, 16), unlike(&found, &expected, 3));
            let of_blocks = unlike_pixels(&blocks, &expected_blocks, 1);
            let others =
                unlike_pixels(&found, &expected, 3).zip(of_blocks).filter(|pixel| *pixel == (true, false)).count();
            let case = format!("{}: {near} pixels not alike, {others} not by the blocks, {far} far apart", view.name);
            eprintln!("{api}, {case}, {of_packs} sections drawn");
            if far > 5 || near > 2000 || others > 40 {
                wrong.push(case);
            }
            if of_packs != reached || (view.name == "thick fog" && drawn == reached) {
                wrong.push(format!("{}: {of_packs} then {drawn} sections drawn of {reached}", view.name));
            }
        }
        assert!(wrong.is_empty(), "{api}: {wrong:#?}");
        glass_goes_over_its_cracks(&mut stage, &format!("{api}, ours"));
        let light = DAY.light();
        stage.draw_with(packs.take());
        stage.r.set_lightmap(light, &rc_env::lightmap(&light));
        glass_goes_over_its_cracks(&mut stage, &format!("{api}, pack"));
        faces_follow_the_eyes(&mut stage, api);
        the_filtering_follows_the_player(&mut stage, api);
    }
}
