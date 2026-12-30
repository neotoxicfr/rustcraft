//! Small things of the world by the shaders of packs: clouds, border of the world, rain, particles, lines, debug displays,
//! leashes, beams, portals, cracks and lightning. What each one looks like stays where our own drawing has it; here are
//! the vertices, the order and the values that the game gives for it.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use rc_pack_shaders::TEXELS_PER_ROW;
use wgpu::util::DeviceExt;

use super::atlas::{Atlases, BLOCKS, ITEMS, PARTICLES};
use super::draws::{Layer, Sampling, Texture, Vertices};
use super::images::{BEAMS, CRACKS, END_SKY, FORCE_FIELD, PORTAL, RAIN, SNOW};
use super::pipelines::{Family, PackShaders, Pencils};
use super::uniforms::{Block, Transforms};
use super::vertices::Vertex;
use crate::block_fx::{BeamVertex, FxFrame, PortalVertex};
use crate::crack::{Cracking, Cracks};
use crate::debug_render::{DebugLines, Segment};
use crate::entity_render::EntityRenderer;
use crate::leash::{ROPE_VERTICES, strip};
use crate::outline::{Outline, line_width};
use crate::particles::{ForPacks, ParticleRenderer};
use crate::sky::Sky;
use crate::sky_mesh::{CloudKey, CloudMap, cloud_bytes};
use crate::weather_render::{Wall, WeatherRenderer};

/// Where the world is seen from.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    /// Of the camera.
    pub rotation: Mat4,
    /// Place of the eyes among the things to draw.
    pub eye: Vec3,
    pub fog: &'a rc_env::Fog,
}

/// Images that the frame itself makes for them, kept from one frame to the next.
#[derive(Default)]
pub(crate) struct Made {
    clouds: Option<CloudImage>,
    /// Of the light levels.
    levels: Option<wgpu::TextureView>,
    /// Where the images of the particles are, in the atlases that bear this stamp.
    particles: Option<(u32, Vec<Place>)>,
}

/// Rank of an atlas in [`PARTICLE_ATLASES`], and the place of an image there: left, top, right, bottom.
type Place = (usize, [f32; 4]);

/// Those of the particles. The game draws them in an order that it does not choose.
const PARTICLE_ATLASES: [&str; 3] = [BLOCKS, ITEMS, PARTICLES];

/// An image of a particle is in the atlas of the particles, any other in the atlas of the items or else of the blocks,
/// which gives its checkerboard for those that are nowhere.
fn places(atlases: &Atlases, images: &ForPacks) -> Vec<Place> {
    let place = |(rank, name): (usize, &String)| {
        let candidates: &[usize] = if rank < images.of_particles { &[2] } else { &[1, 0] };
        let held = candidates
            .iter()
            .find(|at| atlases.get(PARTICLE_ATLASES[**at]).is_some_and(|(atlas, _)| atlas.sprites.contains_key(name)));
        let at = held.or_else(|| candidates.last()).copied().unwrap_or(0);
        (at, atlases.get(PARTICLE_ATLASES[at]).map_or([0.0; 4], |(atlas, _)| atlas.uv(atlas.sprite(name))))
    };
    images.names.iter().enumerate().map(place).collect()
}

/// How the programs read the light levels.
pub(super) const LEVELS: Sampling =
    Sampling { smooth_when_small: true, smooth_when_large: true, repeat: false, mipmaps: false, anisotropy: 0 };

/// The two numbers of a packed light.
fn light(packed: u32) -> [i16; 2] {
    [(packed & 0xff) as i16, (packed >> 8) as i16]
}

/// Faces of the clouds, as the programs read them.
struct CloudImage {
    of: (Arc<CloudMap>, CloudKey),
    faces: u32,
    view: wgpu::TextureView,
}

impl CloudImage {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, map: &Arc<CloudMap>, key: CloudKey) -> CloudImage {
        let mut bytes = cloud_bytes(map, &key);
        let faces = bytes.len() as u32 / 3;
        let rows = (bytes.len() as u32).div_ceil(TEXELS_PER_ROW).max(1);
        bytes.resize((rows * TEXELS_PER_ROW) as usize, 0);
        let desc = wgpu::TextureDescriptor {
            label: Some("cloud faces for a pack"),
            size: wgpu::Extent3d { width: TEXELS_PER_ROW, height: rows, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Sint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let texture = device.create_texture_with_data(queue, &desc, Default::default(), bytemuck::cast_slice(&bytes));
        CloudImage { of: (map.clone(), key), faces, view: texture.create_view(&Default::default()) }
    }
}

/// Of a face made of two triangles, one after the other.
const CORNERS: [usize; 4] = [0, 1, 2, 5];
const FULL_LIGHT: [i16; 2] = [240; 2];

fn quads<T: Copy>(triangles: &[T]) -> impl Iterator<Item = [T; 4]> {
    triangles.as_chunks::<6>().0.iter().map(|face| CORNERS.map(|corner| face[corner]))
}

/// Each end of a line twice, with a way along the line for each end: the program makes it as thick as `line_width`.
pub(super) fn line(a: Vec3, b: Vec3, along: [Vec3; 2], color: [u8; 4], line_width: f32) -> [Vertex; 4] {
    let end = |p: Vec3, way: Vec3| Vertex {
        position: p.to_array(),
        normal: way.to_array(),
        color,
        line_width,
        ..Default::default()
    };
    [end(a, along[0]), end(a, along[0]), end(b, along[1]), end(b, along[1])]
}

/// Order of the faces that blend, seen from the eyes, which are at the origin.
fn far_to_near(mut faces: Vec<[Vertex; 4]>) -> Vec<Vertex> {
    let distance = |face: &[Vertex; 4]| (Vec3::from(face[0].position) + Vec3::from(face[2].position)).length_squared();
    faces.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
    faces.into_flattened()
}

impl PackShaders {
    pub fn record_clouds(&mut self, card: (&wgpu::Device, &wgpu::Queue), view: &View<'_>, sky: &Sky) {
        let (Some(shown), Some(_)) = (sky.clouds(), self.family(Family::Clouds)) else { return };
        let (faces, image) = self.keep_clouds(card, shown.map, shown.key);
        let apart = self.targets.clouds();
        let Some(mut pencils) = self.pencils(Family::Clouds) else { return };
        pencils.place(view, 0.0);
        pencils.draws.set(Block::Clouds { color: shown.color, offset: shown.offset });
        let faces_read = Texture { name: "CloudFaces", view: &image, sampling: Sampling::default() };
        let pipeline = if shown.key.flat { "clouds_flat" } else { "clouds" };
        let gathered = pencils.draws.in_stages();
        let layer = if gathered { Layer::Apart } else { Layer::Translucent };
        pencils.draw((Family::Clouds, layer), pipeline, &[faces_read], Vertices::Numbered(faces * 4));
        // Improved transparency takes them all at once, from their images.
        let Some((colors, depths)) = apart.filter(|_| gathered) else { return };
        let seen = [("InSampler", &colors), ("InDepthSampler", &depths)];
        let seen = seen.map(|(name, view)| Texture { name, view, sampling: Sampling::default() });
        pencils.draw((Family::Clouds, Layer::Translucent), "blit_clouds", &seen, Vertices::Numbered(3));
    }

    /// The faces of these clouds, and how many they are; made if they are not those of the last frame.
    pub(super) fn keep_clouds(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        map: &Arc<CloudMap>,
        key: CloudKey,
    ) -> (u32, wgpu::TextureView) {
        let kept = self.made.clouds.take().filter(|image| Arc::ptr_eq(&image.of.0, map) && image.of.1 == key);
        let image = self.made.clouds.insert(kept.unwrap_or_else(|| CloudImage::new(device, queue, map, key)));
        (image.faces, image.view.clone())
    }

    pub fn record_border(&mut self, view: &View<'_>, wall: &Wall) {
        let Some(mut pencils) = self.pencils(Family::WorldBorder) else { return };
        let Some(texture) = pencils.images.file(FORCE_FIELD, "Sampler0") else { return };
        let ([x, z, scroll, _], eye) = (wall.frame.off, view.eye);
        pencils.place(view, 0.0);
        pencils.draws.set(Block::Transforms(Transforms {
            model_view: view.rotation,
            texture: Mat4::from_translation(Vec3::new(scroll, scroll, 0.0)),
            color: wall.frame.color,
            offset: [x - eye.x, -eye.y, z - eye.z],
        }));
        // The four sides are in one buffer.
        for side in &wall.order {
            let corners = CORNERS.map(|corner| {
                let v = &wall.verts[*side as usize * 6 + corner];
                Vertex { position: v.pos, uv: v.uv, ..Default::default() }
            });
            let at = (Family::WorldBorder, Layer::Translucent);
            pencils.draw(at, "world_border", &[texture], Vertices::From(side * 4, &corners));
        }
    }

    /// Outline of the block looked at, traces of the debug displays and fishing lines. `window`: its width.
    pub fn record_lines(&mut self, view: &View<'_>, outline: &Outline, lines: &DebugLines, window: u32) {
        let Some(mut pencils) = self.pencils(Family::Lines) else { return };
        pencils.place(view, 1.0);
        let at = |p: [f32; 3]| Vec3::from(p) - view.eye;

        let edges = |color: [u8; 4], width: f32| -> Vec<Vertex> {
            let ends = outline.segments().iter().map(|edge| [at(edge.a), at(edge.b)]);
            ends.flat_map(|[a, b]| line(a, b, [(b - a).normalize_or_zero(); 2], color, width)).collect()
        };
        let gathered = pencils.draws.in_stages();
        if outline.high_contrast {
            // Nothing shows through these two: they are solids, with improved transparency too.
            let solid = (Family::Lines, Layer::Solid);
            pencils.draw(solid, "lines_solid", &[], Vertices::World(&edges([0, 0, 0, 255], 7.0)));
            let edges = edges([0x57, 0xff, 0xe1, 255], line_width(window));
            pencils.draw(solid, "lines_solid_with_depth_bias", &[], Vertices::World(&edges));
        } else {
            let layer = (Family::Lines, if outline.is_late() { Layer::Translucent } else { Layer::Blended });
            let edges = edges([0, 0, 0, 102], line_width(window));
            let pipeline = if gathered { "lines_translucent_no_depth_write" } else { "lines_translucent" };
            pencils.draw(layer, pipeline, &[], Vertices::World(&edges));
        }

        // The way of a trace is the whole of it, not a direction.
        let trace = |s: &Segment| {
            let (a, b) = (at(s.a), at(s.b));
            line(a, b, [b - a; 2], s.color, s.width)
        };
        // Each end of a fishing line looks at the other.
        let string = |s: &Segment| {
            let (a, b) = (at(s.a), at(s.b));
            let way = (b - a).normalize_or_zero();
            line(a, b, [way, -way], s.color, -s.width)
        };
        let traces = lines.traces();
        let all = |segments: &[Segment]| segments.iter().flat_map(trace).collect::<Vec<_>>();
        let mut solid: Vec<Vertex> = traces.strings.iter().flat_map(string).collect();
        solid.extend(all(traces.opaque));
        solid.extend(lines.cubes().flat_map(|edge| trace(&edge)));
        let blended = "lines_translucent_no_depth_write";
        for (layer, pipeline, vertices) in [
            (Layer::Traces, "lines_solid", solid),
            (Layer::BlendedTraces, blended, all(traces.translucent)),
            (Layer::Front, "lines_solid", all(traces.front[0])),
            (Layer::Front, blended, all(traces.front[1])),
        ] {
            pencils.draw((Family::Lines, layer), pipeline, &[], Vertices::World(&vertices));
        }
    }

    /// The 3D crosshair, under the `projection` of the hand. After the rest of the world, whose projection this replaces.
    pub fn record_crosshair(&mut self, projection: Mat4, lines: &DebugLines) {
        let crosshair = lines.traces().crosshair;
        let [x, y, z, _, _, _] = crosshair else { return };
        let Some(mut pencils) = self.pencils(Family::Lines) else { return };
        // The game turns and scales the axes of the world; ours are placed already.
        let axis = |s: &Segment| (Vec3::from(s.b) - Vec3::from(s.a)).extend(0.0);
        pencils.draws.set(Block::Projection(projection));
        pencils.draws.set(Block::Fog(None));
        pencils.moved(Mat4::from_cols(axis(x), axis(y), axis(z), Vec3::from(x.a).extend(1.0)), [1.0; 4]);
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let vertices: Vec<Vertex> = std::iter::zip(crosshair, axes.into_iter().cycle())
            .flat_map(|(s, axis)| line(Vec3::ZERO, axis, [axis; 2], s.color, -s.width))
            .collect();
        let (border, colors) = vertices.split_at(vertices.len() / 2);
        let layer = (Family::Lines, Layer::Crosshair);
        pencils.draw(layer, "lines_solid", &[], Vertices::Own(border));
        pencils.draw(layer, "lines_solid_with_depth_bias", &[], Vertices::From(border.len() as u32, colors));
    }

    /// Faces and points of the debug displays.
    pub fn record_debug(&mut self, view: &View<'_>, lines: &DebugLines) {
        let Some(mut pencils) = self.pencils(Family::Debug) else { return };
        let traces = lines.traces();
        let vertex = |p: [f32; 3], color| Vertex {
            position: (Vec3::from(p) - view.eye).to_array(),
            color,
            ..Default::default()
        };
        pencils.place(view, 1.0);
        // All together, but for improved transparency: it gathers those that blend.
        let gathered = pencils.draws.in_stages();
        for layer in [Layer::Solid, Layer::Blended] {
            let here = |color: [u8; 4]| layer == if gathered && color[3] < 255 { Layer::Blended } else { Layer::Solid };
            let faces = traces.faces.iter().filter(|face| here(face.color));
            let faces: Vec<Vertex> = faces.flat_map(|f| f.p.map(|p| vertex(p, f.color))).collect();
            pencils.draw((Family::Debug, layer), "debug_primitive_quads", &[], Vertices::World(&faces));
        }
        let points: Vec<Vertex> =
            traces.points.iter().map(|p| Vertex { line_width: p.width, ..vertex(p.a, p.color) }).collect();
        pencils.place(view, 0.0);
        pencils.draw((Family::Debug, Layer::Traces), "debug_primitive_points", &[], Vertices::World(&points));
    }

    /// `levels`: image of the light levels, the same one from one frame to the next.
    pub fn record_leashes(&mut self, view: &View<'_>, ropes: &[crate::leash::Vertex], levels: &wgpu::Texture) {
        if ropes.is_empty() || self.family(Family::Leash).is_none() {
            return;
        }
        let levels = self.levels(levels);
        let Some(mut pencils) = self.pencils(Family::Leash) else { return };
        pencils.place(view, 0.0);
        let levels = Texture { name: "Sampler2", view: &levels, sampling: LEVELS };
        for rope in ropes.as_chunks::<ROPE_VERTICES>().0 {
            let strip: Vec<Vertex> = strip(rope)
                .map(|v| Vertex {
                    position: (Vec3::from(v.pos) - view.eye).to_array(),
                    color: v.color.to_le_bytes(),
                    light: light(v.light),
                    ..Default::default()
                })
                .collect();
            pencils.draw((Family::Leash, Layer::Solid), "leash", &[levels], Vertices::World(&strip));
        }
    }

    /// The image of the light levels, looked at once.
    pub(super) fn levels(&mut self, levels: &wgpu::Texture) -> wgpu::TextureView {
        self.made.levels.get_or_insert_with(|| levels.create_view(&Default::default())).clone()
    }

    /// Columns of rain, then of snow. `levels`: see [`PackShaders::record_leashes`].
    pub fn record_weather(&mut self, view: &View<'_>, weather: &WeatherRenderer, levels: &wgpu::Texture) {
        if weather.counts == (0, 0) || self.family(Family::Weather).is_none() {
            return;
        }
        let levels = self.levels(levels);
        let Some(mut pencils) = self.pencils(Family::Weather) else { return };
        pencils.place(view, 0.0);
        let levels = Texture { name: "Sampler2", view: &levels, sampling: LEVELS };
        let column = |column: &crate::weather_render::Inst| {
            let (corners, opacity) = column.corners(&weather.frame, view.eye);
            corners.map(|(at, uv)| Vertex {
                position: (Vec3::from(at) - view.eye).to_array(),
                uv,
                color: [255, 255, 255, opacity],
                light: light(column.light),
                ..Default::default()
            })
        };
        let vertices: Vec<Vertex> = weather.insts.iter().flat_map(column).collect();
        // Both in one buffer.
        let first = weather.counts.0 * 4;
        let (rain, snow) = vertices.split_at(first as usize);
        for (file, vertices) in [(RAIN, Vertices::Own(rain)), (SNOW, Vertices::From(first, snow))] {
            let Some(texture) = pencils.images.file(file, "Sampler0") else { return };
            pencils.draw((Family::Weather, Layer::Translucent), "particles_weather", &[texture, levels], vertices);
        }
    }

    /// `levels`: see [`PackShaders::record_leashes`].
    pub fn record_particles(&mut self, view: &View<'_>, particles: &ParticleRenderer, levels: &wgpu::Texture) {
        let Some(images) = particles.for_packs().filter(|_| self.family(Family::Particles).is_some()) else { return };
        let (levels, known) = (self.levels(levels), self.made.particles.take());
        let Some(mut pencils) = self.pencils(Family::Particles) else { return };
        let Some(atlases) = pencils.atlases else { return };
        let known = known.filter(|(stamp, _)| *stamp == atlases.stamp);
        let known = known.unwrap_or_else(|| (atlases.stamp, places(atlases, images)));
        pencils.place(view, 0.0);
        let levels = Texture { name: "Sampler2", view: &levels, sampling: LEVELS };
        let axes = particles.camera_axes();
        let layers = [(Layer::Solid, "particles_opaque"), (Layer::Translucent, "particles_translucent")];
        for ((layer, pipeline), drawn) in layers.into_iter().zip(particles.drawn_by_packs()) {
            let mut faces: [Vec<Vertex>; PARTICLE_ATLASES.len()] = Default::default();
            for (particle, shown) in drawn {
                let (atlas, [left, top, right, bottom]) = known.1[shown.image as usize];
                let across = |part: f32| left + (right - left) * part;
                let down = |part: f32| top + (bottom - top) * part;
                let [u0, v0, u1, v1] = shown.part;
                let uvs = [[u1, v1], [u1, v0], [u0, v0], [u0, v1]].map(|[u, v]| [across(u), down(v)]);
                let vertex = |(at, uv): (Vec3, [f32; 2])| Vertex {
                    position: (at - view.eye).to_array(),
                    uv,
                    color: particle.color(),
                    light: light(particle.light()),
                    ..Default::default()
                };
                faces[atlas].extend(particle.corners(axes).into_iter().zip(uvs).map(vertex));
            }
            for (name, vertices) in PARTICLE_ATLASES.into_iter().zip(&faces) {
                let Some((_, image)) = atlases.get(name) else { continue };
                let image = Texture { name: "Sampler0", view: image, sampling: Sampling::default() };
                pencils.draw((Family::Particles, layer), pipeline, &[image, levels], Vertices::World(vertices));
            }
        }
        self.made.particles = Some(known);
    }

    pub fn record_beams(&mut self, view: &View<'_>, frame: &FxFrame) {
        let Some(mut pencils) = self.pencils(Family::Beams) else { return };
        pencils.place(view, 0.0);
        for (vertices, layer, pipeline) in [
            (&frame.beams, Layer::Solid, "beacon_beam__opaque"),
            (&frame.halos, Layer::Blended, "beacon_beam__translucent"),
        ] {
            for (rank, file) in BEAMS.iter().enumerate() {
                let Some(texture) = pencils.images.file(file, "Sampler0") else { return };
                let vertex = |v: BeamVertex| Vertex {
                    position: (Vec3::from(v.pos) - view.eye).to_array(),
                    color: v.color.to_le_bytes(),
                    uv: v.uv,
                    light: FULL_LIGHT,
                    ..Default::default()
                };
                let faces = quads(vertices).filter(|face| face[0].tex as usize == rank);
                let faces = far_to_near(faces.map(|face| face.map(vertex)).collect());
                pencils.draw((Family::Beams, layer), pipeline, &[texture], Vertices::World(&faces));
            }
        }
    }

    pub fn record_portals(&mut self, view: &View<'_>, frame: &FxFrame) {
        let Some(mut pencils) = self.pencils(Family::Portals) else { return };
        let images = [(END_SKY, "Sampler0"), (PORTAL, "Sampler1")].map(|(file, name)| pencils.images.file(file, name));
        let [Some(sky), Some(portal)] = images else { return };
        pencils.place(view, 0.0);
        for (layers, pipeline) in [(15, "end_portal"), (16, "end_gateway")] {
            let faces = quads(&frame.portals).filter(|face| face[0].layers == layers).flatten();
            let place = |v: PortalVertex| (Vec3::from(v.pos) - view.eye).to_array();
            let faces: Vec<Vertex> = faces.map(|v| Vertex { position: place(v), ..Default::default() }).collect();
            pencils.draw((Family::Portals, Layer::Solid), pipeline, &[sky, portal], Vertices::World(&faces));
        }
    }

    pub fn record_cracks(&mut self, view: &View<'_>, cracks: &Cracks) {
        let Some(mut pencils) = self.pencils(Family::Cracks) else { return };
        pencils.place(view, 0.0);
        for (layer, which) in [
            (Layer::Solid, Cracking::Blocks),
            (Layer::OnModels, Cracking::Models),
            (Layer::Translucent, Cracking::Blended),
        ] {
            let gathered = which == Cracking::Blended && pencils.draws.in_stages();
            let files = &CRACKS[if gathered { 10..20 } else { 0..10 }];
            for (stage, file) in files.iter().enumerate() {
                let Some(texture) = pencils.images.file(file, "Sampler0") else { return };
                let vertex = |v: crate::crack::Vertex, of_block: u32| Vertex {
                    position: (Vec3::from(v.pos) - view.eye).to_array(),
                    color: [255; 4],
                    uv: v.uv,
                    light: light(of_block),
                    ..Default::default()
                };
                let faces = quads(cracks.vertices(which)).zip(cracks.lights(which));
                let faces = faces.filter(|(face, _)| face[0].stage as usize == stage);
                let faces = far_to_near(faces.map(|(face, light)| face.map(|v| vertex(v, light))).collect());
                pencils.draw((Family::Cracks, layer), "crumbling", &[texture], Vertices::World(&faces));
            }
        }
    }

    /// Lightning bolts, and rays of the dragons that die.
    pub fn record_lightning(&mut self, view: &View<'_>, entities: &EntityRenderer) {
        let Some(mut pencils) = self.pencils(Family::Lightning) else { return };
        pencils.place(view, 0.0);
        let vertex = |p: Vec3, color: u32| Vertex {
            position: (p - view.eye).to_array(),
            color: color.to_le_bytes(),
            ..Default::default()
        };
        let bolts = entities.bolts().map(|(corners, color)| corners.map(|p| vertex(p, color)));
        let layer = (Family::Lightning, Layer::Blended);
        pencils.draw(layer, "additive_visual_effect__quads", &[], Vertices::World(&far_to_near(bolts.collect())));
        let rays: Vec<Vertex> = entities.rays().map(|(p, color)| vertex(p, color)).collect();
        pencils.draw(layer, "additive_visual_effect__triangles", &[], Vertices::World(&rays));
    }
}

impl Pencils<'_> {
    /// Camera and fog of the world. `nearer`: steps towards the eyes, for a line to show over the face it runs along.
    fn place(&mut self, view: &View<'_>, nearer: f32) {
        self.draws.set(Block::Fog(Some(view.fog)));
        self.moved(view.rotation * Mat4::from_scale(Vec3::splat(1.0 - nearer / 4096.0)), [1.0; 4]);
    }
}
