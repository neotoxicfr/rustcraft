//! One frame of the renderer: camera uniforms, the uploads of every layer, the passes in order (world,
//! improved transparency, silhouettes of the glowing entities, hand, their outlines, screen effects,
//! interface, menu blur), submission and presentation.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use rc_mesh::visibility::Graph;

use super::backdrop::Reads;
use super::capture::surface_state;
use super::column_upload::walk_connectivity;
use super::compiled_sections::ColumnSquare;
use super::fog_cull::{self, WalkInputs};
use super::frustum::{self, MeshingView, frustum_planes};
use super::regions::identity_buffer;
use super::terrain_draw::indexed_args;
use super::{
    CAM_GUI, CAM_HAND, CAM_TOTEM, CAM_WORLD, CameraUniform, DEPTH_CLEAR, DrawArgs, DrawIndexedArgs, DrawKey, FrameEnv,
    Renderer, VisSnapshot, WalkKey, WalkResult, lists, perspective,
};
use crate::entity_render::{Half, items_3d_lights, world_lights};
use crate::gpu_time::Role;
use crate::options::Options;
use crate::pack_shaders::copies::FullScreen;
use crate::pack_shaders::draws::{Draws, Layer, Phase};
use crate::pack_shaders::entities::View;
use crate::pack_shaders::gui::PackImages;
use crate::pack_shaders::oit::StageImages;
use crate::pack_shaders::pipelines::{self, Family, PackShaders};
use crate::pack_shaders::post_chain::{DepthsRead, Drawn, GameImages, Moments};
use crate::pack_shaders::terrain::Expander;
use crate::pack_shaders::uniforms::{Block, FrameValues, time_for_effects};
use crate::pack_shaders::{PackShaderSources, atlas, fx};
use crate::perf_log::ListStage;
use crate::present_watch::Stage;
use crate::sky::SkyOrder;

impl Renderer {
    /// Draws and presents a frame; `false` if the surface provided nothing (hidden window,
    /// timeout, reconfiguration): the caller then counts no displayed frame.
    pub fn render(&mut self, eye: [f64; 3], yaw: f32, pitch: f32, min_y: i32, height: i32, env: &FrameEnv) -> bool {
        if let Some(t) = &mut self.timer {
            t.collect();
        }
        self.collect_world_icon();
        self.screenshots.collect(&self.device);
        let frame = match self.surface.image_for_this_frame() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                if std::mem::take(&mut self.warned_surface) {
                    eprintln!("presentation resumed: the surface provides frames again");
                }
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.reconfigure_surface();
                return false;
            }
            other => {
                if !self.warned_surface {
                    self.warned_surface = true;
                    eprintln!("presentation blocked: the surface provides no frame ({})", surface_state(&other));
                }
                return false;
            }
        };
        // CPU work of the frame: from the acquired frame to the upload to the GPU (excluding the wait for display).
        let t_cpu = Instant::now();
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());

        // Camera frame: integer origin (x, z) in the shader, fractional part here.
        // Game convention: yaw 0 = towards +z, angles increasing towards −x; positive pitch = downwards.
        let (origin, local, view_m) = crate::camera::view_matrix(eye, yaw, pitch);
        let sky_view = crate::camera::view_rotation(yaw, pitch);
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        let perspective = |fov: f32| perspective(fov, aspect, 0.05, env.far);
        // World projection = P × shake × sway (view space, `hand-camera.md` § 1.1).
        let proj = perspective(self.view.fov) * self.view.tilt * self.distort;
        let view_proj = proj * view_m;
        // Section sorting: same view without shake, field max(fov, option) (§ 1.1).
        let cull_view_proj = perspective(self.view.cull_fov) * view_m;
        // Instant of the frame for the appearance fade (same instant CPU- and GPU-side).
        let frame_now = Instant::now();
        let uniform = CameraUniform {
            view_proj: view_proj.to_cols_array_2d(),
            origin: [origin[0], min_y, origin[1], i32::from(self.rgss)],
            shade: self.shade,
            fade_now: self.fade_ring.clock(frame_now),
            fade_len: (self.fade_secs * 1e6) as f32,
            // What the terrain reads at its pixel is known, and sent, once everything is uploaded.
            eye: [local.x, local.y, local.z, 0.0],
            fog_color: env.fog.color,
            fog: [env.fog.env_start, env.fog.env_end, env.fog.render_start, env.fog.render_end],
            fog_sky: [env.fog.sky_end, env.fog.cloud_end],
            atlas_texel: self.atlas_texel,
            sky_color: env.sky,
            sky_view_proj: (proj * sky_view).to_cols_array_2d(),
        };
        // Hand: own projection (hand field, without shake: it is in the hand's stack),
        // same frame, fog and lights as the world.
        if self.view.hand {
            let hand =
                CameraUniform { view_proj: (perspective(self.view.hud_fov) * view_m).to_cols_array_2d(), ..uniform };
            self.cameras.set(CAM_HAND, bytemuck::bytes_of(&hand));
        }
        // Totem and 3D crosshair: same projection, without the view rotation (pose in the view frame), without fog.
        if self.view.hand || self.debug_lines.shows_crosshair() {
            let totem = uniform.overlay(perspective(self.view.hud_fov).to_cols_array_2d(), [0.0; 4]);
            self.cameras.set(CAM_TOTEM, bytemuck::bytes_of(&totem));
        }
        // Interface models: x to the right and y upwards in interface units (y = −row),
        // z towards the screen, (reversed) depth in [0.5, 1] (always in front of the hand), without fog.
        let mut screen_projection = None;
        if self.gui.has_models() {
            // Same projected size as the 2D interface (unrounded, like the game).
            let (w, h) = (self.gui.proj[0].max(1.0), self.gui.proj[1].max(1.0));
            let vp = glam::Mat4::from_cols(
                glam::Vec4::new(2.0 / w, 0.0, 0.0, 0.0),
                glam::Vec4::new(0.0, 2.0 / h, 0.0, 0.0),
                glam::Vec4::new(0.0, 0.0, 0.001, 0.0),
                glam::Vec4::new(-1.0, 1.0, 0.75, 1.0),
            );
            screen_projection = Some(vp);
            let g = uniform.overlay(vp.to_cols_array_2d(), [0.0, 0.0, 1000.0, 0.0]);
            self.cameras.set(CAM_GUI, bytemuck::bytes_of(&g));
        }
        let sky_vp = proj * sky_view;
        self.sky.hide_bottom(&self.queue, sky_vp, env.occluder.map(|angles| (angles, env.fog.color)));
        self.sky.prepare(&self.device, &self.queue, &mut self.up, sky_vp, &env.bodies, env.dome, eye);
        if let Some(p) = self.panorama.as_mut().filter(|_| self.show_panorama) {
            p.prepare(&self.queue, &mut self.up, (self.config.width, self.config.height));
            self.gui.game_panorama_veil();
        }
        // Improved transparency: texts stored (solids or stages) as soon as the frame is uploaded.
        let oit_on = self.improves_transparency();
        self.tags.oit = oit_on;
        self.text_displays.oit = oit_on;
        self.gui.upload(&self.device, &self.queue, &mut self.up);
        let [entities_by_packs, items_by_packs] =
            [Family::Entities, Family::Items].map(|family| self.drawn_by_packs(family));
        if let Some(e) = &mut self.entities {
            e.hand_over(entities_by_packs, items_by_packs);
            e.upload(&self.device, &self.queue, &mut self.up);
        }
        if let Some(icons) = &mut self.gui.items {
            let with_entities = self.entities.is_some();
            icons.hand_over([entities_by_packs && with_entities, items_by_packs && with_entities]);
        }
        let gui = &self.gui;
        let through = crate::glyph_pool::through_walls(self.tags.seen(), self.text_displays.seen(), local);
        self.tags.upload(&through, &self.device, &self.queue, &mut self.up, gui.glyph_gen, || gui.glyph_view());
        self.block_text.upload(&self.device, &self.queue, &mut self.up, gui.glyph_gen, || gui.glyph_view());
        let (device, queue) = (&self.device, &self.queue);
        self.text_displays.upload(&through, device, queue, &mut self.up, gui.glyph_gen, || gui.glyph_view());
        if let Some(e) = &self.entities {
            self.block_fx.upload(&self.queue, &mut self.up, &e.blocks.fx);
        }
        let size = (self.config.width, self.config.height);
        self.outline.upload(&self.queue, &mut self.up, size);
        self.cracks.upload(&self.queue, &mut self.up);
        self.leash.upload(&self.queue, &mut self.up);
        self.debug_lines.upload(&self.device, &self.queue, &mut self.up, size, &self.gui);
        self.particles.upload(&self.device, &self.queue, &mut self.up);
        self.weather.upload(&self.device, &self.queue, &mut self.up);
        // What the shaders and the effects of the packs read.
        let nether = self.shade == rc_mesh::wire::SHADE_NETHER;
        let directions = |lights: [[f32; 4]; 2]| lights.map(|[x, y, z, _]| [x, y, z]);
        let fog = &env.fog;
        let ([r, g, b, a], [sky_end, cloud_end]) = (fog.color, [fog.sky_end, fog.cloud_end]);
        let (game_time, partial_tick) = time_for_effects(self.post_time, self.show_panorama);
        let values = FrameValues {
            camera: eye,
            glint_strength: self.entities.as_ref().map_or(0.0, |e| e.glint.1),
            game_time,
            partial_tick,
            size,
            menu_blur: self.post_blur,
            rgss: self.rgss,
            lights: directions(world_lights(nether)),
            fog: Some([
                r, g, b, a, fog.env_start, fog.env_end, fog.render_start, fog.render_end, sky_end, cloud_end,
            ]),
        };
        // Screen effects of the frame, outlines of the glowing entities and menu blur: what the packs have to say about
        // them, and the depths their programs read.
        let mut effects = std::mem::take(&mut self.post_effects);
        let glow = self.shows_glow();
        let blur_radius = self.gui.blur_radius();
        let moments = Moments { outline: glow, menu: blur_radius.is_some(), transparency: oit_on.then_some(proj) };
        let depths_read = match self.pack_effects.as_mut().filter(|_| self.can_capture) {
            Some(packs) => {
                let (device, queue, format) = (&self.device, &self.queue, self.config.format);
                packs.prepare(device, queue, &mut self.up, format, &values, &mut effects, moments)
            }
            None => DepthsRead::default(),
        };
        // Improved transparency: targets and pipelines prepared as needed, targets freed otherwise;
        // first the depth targets, with the usage the option and the effects of the packs need.
        self.keep_depth_usage(oit_on || depths_read.world, depths_read.hand);
        if oit_on {
            self.prepare_oit(proj);
        } else if let Some(o) = &mut self.oit {
            o.release();
        }
        if let Some(packs) = &mut self.pack_shaders {
            let stages = self.oit.as_ref().filter(|_| oit_on);
            packs.begin(
                &values,
                stages.map(|oit| StageImages {
                    bounds: oit.culled().clone(),
                    coefficients: oit.coefficients().clone(),
                }),
            );
            // The families drawn this way are recorded here, those of the world first: they are one batch.
            packs.draws.set(Block::Projection(proj));
            packs.record_sky(sky_view, env);
            packs.record_light();
            let seen = fx::View { rotation: sky_view, eye: local, fog: &env.fog };
            packs.record_clouds((&self.device, &self.queue), &seen, &self.sky);
            packs.record_border(&seen, &self.weather.wall);
            packs.record_cracks(&seen, &self.cracks);
            packs.record_leashes(&seen, &self.leash.verts, &self.lightmap);
            packs.record_lines(&seen, &self.outline, &self.debug_lines, size.0);
            packs.record_debug(&seen, &self.debug_lines);
            packs.record_particles(&seen, &self.particles, &self.lightmap);
            packs.record_weather(&seen, &self.weather, &self.lightmap);
            if let Some(e) = &self.entities {
                packs.record_lightning(&seen, e);
                packs.record_portals(&seen, &e.blocks.fx);
                packs.record_beams(&seen, &e.blocks.fx);
            }
            packs.record_crosshair(perspective(self.view.hud_fov), &self.debug_lines);
            let world = View {
                projection: proj,
                rotation: sky_view,
                eye: local,
                fog: Some(&env.fog),
                lights: directions(world_lights(self.shade == rc_mesh::wire::SHADE_NETHER)),
                flat: false,
                target: None,
                scissor: None,
            };
            let hand = View { projection: perspective(self.view.hud_fov), ..world };
            let light = packs.light_view(&self.lightmap);
            let gui = &self.gui;
            let texts = |packs: &mut _, hand, view: &View<'_>| gui.record_world_texts(packs, hand, view, &light);
            if let Some(e) = self.entities.as_mut().filter(|_| entities_by_packs || items_by_packs) {
                let still = View { rotation: glam::Mat4::IDENTITY, eye: glam::Vec3::ZERO, fog: None, ..hand };
                let totem = View { lights: directions(items_3d_lights()), ..still };
                let of_screens = directions(crate::special::entity_in_ui_lights());
                let target = self.gui.size_of_models(&self.device);
                let screen = View { lights: of_screens, flat: true, target, ..still };
                let screens = screen_projection.map(|projection| View { projection, ..screen });
                let views = [Some(world), self.view.hand.then_some(hand), self.view.hand.then_some(totem), screens];
                let gpu = (&self.device, &self.queue);
                e.record_for_packs(gpu, packs, &self.lightmap, views, |packs, part, view| {
                    if part <= 1 {
                        texts(packs, part == 1, view);
                    }
                });
                if let Some(icons) = &mut self.gui.items {
                    e.record_icons(gpu, packs, icons);
                }
            } else {
                texts(packs, false, &world);
                if self.view.hand {
                    packs.draws.new_batch();
                    texts(packs, true, &hand);
                }
            }
            if let Some(p) = self.panorama.as_ref().filter(|_| self.show_panorama) {
                p.record(packs, size);
            }
            self.gui.record_game_faces(packs, &values);
            // Last: its water stays out of the boats, if there is any.
            packs.draws.set(Block::Projection(proj));
            packs.record_terrain(&seen, &self.lightmap);
            packs.draws.upload(&self.queue, &mut self.up);
        }
        // What the terrain reads at its pixel. The terrain of the packs has its own way for the boats, and none for the
        // sky.
        let our_terrain = !self.drawn_by_packs(Family::Terrain);
        if let Some(e) = &mut self.entities {
            e.keep_water_mask_apart(&self.device, oit_on || our_terrain);
        }
        let clouds = oit_on && self.sky.has_clouds() && !self.drawn_by_packs(Family::Clouds);
        // Without a sky nor clouds, what is behind the terrain has the colour of the fog: nothing to draw apart.
        let something_behind = env.dome || env.bodies.end.is_some() || clouds;
        let reads = Reads {
            sky: self.improved_fog && our_terrain && !self.show_panorama && something_behind,
            clouds,
            boats: !oit_on && our_terrain && self.hides_water(),
        };
        self.backdrop.prepare(&self.device, size, reads);
        let [x, y, z, _] = uniform.eye;
        let uniform = CameraUniform { eye: [x, y, z, reads.flags()], ..uniform };
        self.cameras.set(CAM_WORLD, bytemuck::bytes_of(&uniform));
        self.cameras.flush(&mut self.up, &self.queue);
        // Appearance fade: visibilities of the recent columns (0 → 1 over `fade_secs`), or
        // only births and ends of fade on the GPU (`RUSTCRAFT_OPT_FADEGPU`).
        match self.fade_ring.frame(frame_now, self.fade_secs) {
            crate::terrain_shader::FadeWrite::None => {}
            crate::terrain_shader::FadeWrite::All(ring) => {
                self.up.write(&self.queue, &self.fade, 0, bytemuck::cast_slice(ring));
            }
            crate::terrain_shader::FadeWrite::Slots { slots, ring } => {
                for &s in slots {
                    let s = s as usize;
                    self.up.write(&self.queue, &self.fade, s as u64 * 4, bytemuck::cast_slice(&ring[s..s + 1]));
                }
            }
        }
        let planes = frustum_planes(cull_view_proj);
        // Kept for the meshing, which only remeshes the dirty sections in view (frustum moved back
        // as the game's: the sections right behind the camera are rebuilt too).
        let forward = crate::camera::axes(yaw, pitch).2;
        let meshing_view = MeshingView::new(planes, origin, eye, forward, min_y, height / 16);
        if self.meshing_view != Some(meshing_view) {
            self.meshing_view_rev += 1;
        }
        self.meshing_view = Some(meshing_view);
        // Work targets of the menu blur and of the image effects: freed once idle for a few seconds.
        self.blur.release_idle_targets(frame_now);
        self.post_fx.release_idle_targets(frame_now);
        // Storage of the next frame's objects (solids or stages).
        let lightning_by_packs = self.drawn_by_packs(Family::Lightning);
        if let Some(e) = &mut self.entities {
            e.oit = oit_on;
            e.lightning_by_packs = lightning_by_packs;
        }

        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        if let Some(t) = &mut self.timer {
            t.begin(&mut enc);
        }
        if let Some(packs) = &mut self.pack_shaders {
            packs.encode_light(&mut enc, &self.lightmap, self.lightmap_colors.as_ref());
            packs.encode_apart(&mut enc);
        }
        // Last pass of the frame: that of the interface after the blur if there is one.
        let last_pass = blur_radius.is_none();
        let packs = self.pack_shaders.as_ref();
        self.gui.encode_items(&self.queue, &mut self.up, &mut enc, self.timer.as_ref(), packs);
        self.gui.encode_asides(&mut enc, self.pack_draws_lists(), |pass| self.draw_models_of_screens(pass));
        // The pass that draws the hand and the interface.
        let post = !effects.is_empty() && self.can_capture;
        // A world icon is copied between the hand and the interface: their own passes then.
        let mut world_icon = self.world_icon_request.take();
        let world_icon_copied = world_icon.is_some();
        // The shaders of the packs read the depth they draw at: the whole range for the world, then for the hand.
        let hand_pass = if world_icon_copied || self.pack_shaders.as_ref().is_some_and(PackShaders::draw_on_the_frame) {
            HandPass::Own
        } else {
            HandPass::of_frame(PassMerges::from_switches(), oit_on, glow, post)
        };
        let full_viewport = PassViewport::full((self.config.width, self.config.height));
        let hand_in_world_pass = hand_pass == HandPass::InWorldPass;
        let world_viewport =
            if hand_in_world_pass { full_viewport.with_depth(0.0, WORLD_DEPTH_SHARE) } else { full_viewport };
        // Background: fog colour, like the game (§ 7.4).
        let fog_color = {
            let c = env.fog.color.map(f64::from);
            wgpu::Color { r: c[0], g: c[1], b: c[2], a: 0.0 }
        };
        let sky_parts = SkyParts::of_frame(env);
        if reads.boats {
            let mut pass = self.backdrop.begin_boats(&mut enc, self.stamp("inside of the boats", Role::Inner));
            // The depths of the world pass, that they are compared to.
            world_viewport.set(&mut pass);
            self.draw_water_mask(&mut pass);
        }
        if reads.clouds {
            let mut pass = self.backdrop.begin_clouds(&mut enc, self.stamp("clouds", Role::Inner));
            self.sky.draw_clouds(&mut pass);
        }
        if reads.sky {
            let stamp = self.stamp("sky behind the terrain", Role::Inner);
            let mut pass = self.backdrop.begin_sky(&mut enc, fog_color, &self.depth, stamp);
            pass.set_bind_group(0, &self.bind, &[]);
            self.draw_sky(&mut pass, WorldSky { parts: sky_parts, world_viewport: full_viewport, drawn: false });
        }
        let drawn: (usize, u64);
        {
            let role = if hand_in_world_pass && last_pass { Role::WorldAndLast } else { Role::World };
            let timestamp_writes = self.stamp("world", role);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(fog_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                        store: self.depth_paths.store(oit_on || depths_read.world),
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes,
                ..Default::default()
            });
            // Diagnostic: fragments and triangles of the world pass (real overdraw).
            if let Some(t) = &self.timer {
                t.stats_begin(&mut pass);
            }
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(2, &self.backdrop.bind, &[]);
            if hand_in_world_pass {
                world_viewport.set(&mut pass);
            }
            let sky = WorldSky { parts: sky_parts, world_viewport, drawn: reads.sky };
            // The shaders of the packs draw the sky without testing the depth, like the game: before everything.
            let sky_after_opaque =
                reads.sky || self.sky.order() == SkyOrder::AfterOpaque && !self.drawn_by_packs(Family::Sky);
            if !sky_after_opaque {
                self.draw_sky(&mut pass, sky);
            }
            // Sections reached from the camera (occlusion sorting, docs/specs/visibility.md),
            // kept if their box (one block of margin: a model may overflow) is in the field.
            let t_vis = Instant::now();
            let sections = height / 16;
            let cam_col = (eye[0].floor() as i32 >> 4, eye[2].floor() as i32 >> 4);
            // The game's walk keeps to the render distance, whatever columns are held beyond it.
            let radius = env.render_distance;
            self.reposition_compiled_sections(ColumnSquare { center: cam_col, radius });
            crate::perf_log::list_stage(ListStage::Radius, t_vis.elapsed());
            let t_walk = Instant::now();
            // Fog of the frame (`fog_cull`): the sections it hides whole are not drawn, and under
            // `RUSTCRAFT_OPT_FOG_CULL_CUTS_WALK` the walk itself stops at a sight limit.
            let fog_paths = fog_cull::FogCullPaths::from_switches();
            let frame_draws = fog_cull::FrameDraws {
                farthest_fog_piercing_draw: self.farthest_fog_piercing_draw(local),
                improved_transparency: oit_on,
                depth_read: depths_read.world,
            };
            let fog_reach =
                if self.fog_cull_suspended { None } else { fog_cull::FogReach::of_frame(env, frame_draws, fog_paths) };
            let sight_limit = fog_cull::walk_sight_limit(fog_reach, fog_paths);
            // Walk redone only if the camera or the columns changed, in a background task
            // like the game: we draw with the last result to arrive (one frame of lag at
            // most); the very first is computed in place. Camera counted in cells of 8 blocks
            // like the game (not at each step: the walk and its copies cost every frame
            // while walking).
            let key: WalkKey =
                (fog_cull::cell_of(eye), self.vis_rev, self.occlusion, min_y, sections, sight_limit.to_bits(), radius);
            while let Ok(walk) = self.graph_rx.try_recv() {
                self.apply_walk(walk);
            }
            // The fog shows farther than the walk in use looked (the camera left water, an effect
            // ended), or the eye travelled farther from where that walk started than its sight
            // limit allows for (a walk that took long, a fast flight): the sections it left out
            // must be drawn on this very frame, so the walk is redone on the spot, without waiting
            // for the buffers of a walk still running.
            let widen_now = self.reached_sight_limit < sight_limit
                || fog_cull::eye_outran_walk(self.reached_eye, eye, self.reached_sight_limit);
            let free_graph = if self.reached_key != Some(key) || widen_now {
                self.graph.take().or_else(|| widen_now.then(Graph::default))
            } else {
                None
            };
            if let Some(graph) = free_graph {
                self.reached_key = Some(key);
                let snapshot = self.vis_snapshot.current(self.vis_rev).unwrap_or_else(|| self.remake_vis_snapshot());
                let inputs = WalkInputs { eye, min_y, sections, radius, occlusion: self.occlusion, sight_limit };
                self.graph_args = Some(inputs);
                self.walk_launches += 1;
                let launch = self.walk_launches;
                self.visible_set_age.launched(key);
                let job = move || walk_task(graph, &snapshot, &inputs, launch);
                if self.reached.is_empty() || widen_now {
                    self.apply_walk(job());
                } else {
                    let tx = self.graph_tx.clone();
                    rayon::spawn(move || {
                        let _ = tx.send(job());
                    });
                }
            }
            crate::perf_log::list_stage(ListStage::WalkLaunch, t_walk.elapsed());
            if crate::perf_log::on() {
                crate::display_delay::report_visible_set(self.visible_set_age.drawn(&key, frame_now));
            }
            // Sections reached as a set, for the entity visibility test.
            let t_set = Instant::now();
            if self.reached_set.0 != self.reached_gen {
                let reach = match self.reached_grid.take() {
                    Some(g) => lists::Reach::Grid(g),
                    None => lists::Reach::Set(self.reached.iter().copied().collect()),
                };
                self.reached_set = (self.reached_gen, min_y, sections, Arc::new(reach));
            }
            crate::perf_log::list_stage(ListStage::ReachedSet, t_set.elapsed());
            // Sections the terrain draws: the reached ones, without those the fog hides whole.
            let t_fog = Instant::now();
            self.drawn_sections.refresh(&self.reached, self.reached_gen, eye, min_y, fog_reach);
            let in_sight = self.drawn_sections.sections(&self.reached).len();
            crate::perf_log::stage_time("us_fog_cull_per_frame", t_fog.elapsed());
            crate::perf_log::counter("terrain_sections_reached_per_frame", self.reached.len() as u64);
            crate::perf_log::counter("terrain_sections_in_sight_per_frame", in_sight as u64);
            // Runs of consecutive visible sections per column (the sections are sorted by column
            // then height), in a reused buffer; each column points a range into it.
            let size = (self.config.width, self.config.height);
            let draw_key: DrawKey = (
                eye.map(f64::to_bits),
                yaw.to_bits(),
                u64::from(pitch.to_bits()) | u64::from(self.view.cull_fov.to_bits()) << 32,
                self.columns_rev,
                self.drawn_sections.generation(),
                size,
                min_y,
                sections,
            );
            let lists_changed = self.draw_key != Some(draw_key);
            let rebuilt = draw_list_stages(
                self,
                lists_changed,
                |r| r.resort_translucent_columns(eye, min_y, cam_col, oit_on),
                |r| r.rebuild_draw_lists(&planes, origin, eye, min_y, sections, t_vis),
                |resort_time| crate::perf_log::list_stage(ListStage::Resort, resort_time),
            );
            if let Some(d) = rebuilt {
                (self.drawn_cache, self.draw_key) = (d, Some(draw_key));
            }
            drawn = self.drawn_cache;
            if let Some(terrain) = self.pack_shaders.as_mut().and_then(|packs| packs.terrain.as_mut()) {
                let (ring, seconds) = (&self.fade_ring, self.fade_secs);
                let gone_by = |column| ring.visibility(column, seconds).unwrap_or(0.0);
                terrain.send_sections((&self.queue, &mut self.up), lists_changed, ring.fades(), gone_by);
            }
            self.count_terrain_draws();
            // Sky after the opaque terrain: drawn by the loop with the features, at the head of the
            // translucent layer, or here when the loop did not reach that layer.
            let entities_done = self.encode_terrain_batches(&mut pass, oit_on, sky_after_opaque.then_some(sky));
            if sky_after_opaque && !entities_done {
                self.draw_sky(&mut pass, sky);
            }
            if oit_on {
                self.draw_solid_features(&mut pass);
            } else {
                if !entities_done {
                    self.draw_opaque_features(&mut pass);
                }
                // Translucent particles after the translucent terrain.
                pass.set_bind_group(0, &self.bind, &[]);
                if !self.pack_draws(Family::Particles, Layer::Translucent, &mut pass) {
                    self.particles.draw_translucent(&mut pass);
                }
                if !self.pack_draws(Family::Lines, Layer::Translucent, &mut pass) {
                    self.outline.draw(&mut pass, true);
                }
                // Clouds after the translucent terrain.
                if !self.pack_draws(Family::Clouds, Layer::Translucent, &mut pass) {
                    self.sky.draw_clouds(&mut pass);
                }
                // Weather after the clouds (`sky.md` § 1).
                pass.set_bind_group(0, &self.bind, &[]);
                if !self.pack_draws(Family::Weather, Layer::Translucent, &mut pass) {
                    self.weather.draw(&mut pass);
                }
                if !self.pack_draws(Family::WorldBorder, Layer::Translucent, &mut pass) {
                    self.weather.wall.draw(&mut pass);
                }
                self.draw_over_the_world(&mut pass, depths_read.world);
                // Panorama of the out-of-world screens: covers everything, under the interface.
                self.draw_panorama(&mut pass);
            }
            // Pipeline statistics of the world alone: closed before the hand.
            if let Some(t) = &self.timer {
                t.stats_end(&mut pass);
            }
            if hand_in_world_pass {
                // The hand and the interface in the depth share in front of the world's.
                full_viewport.with_depth(WORLD_DEPTH_SHARE, 1.0).set(&mut pass);
                self.encode_hand_and_interface(&mut pass, post);
            }
        }
        if oit_on {
            self.draw_oit(&mut enc, &view);
            // After the composition: see-through labels, then "always in front" traces. None of them
            // tests the depth, and they only write it for an effect that reads it: the hand then has a pass
            // of its own. One that also holds the hand clears it (the hand is in front of everything)
            // instead of loading it.
            let holds_hand = hand_pass == HandPass::InAfterTransparencyPass;
            let (label, role) = match (holds_hand, last_pass) {
                (true, true) => ("after transparency, hand and interface", Role::Last),
                (true, false) => ("after transparency, hand and interface", Role::Inner),
                (false, _) => ("after transparency", Role::Inner),
            };
            let load = if holds_hand { wgpu::LoadOp::Clear(DEPTH_CLEAR) } else { wgpu::LoadOp::Load };
            let depth = wgpu::Operations { load, store: self.depth_paths.store(depths_read.world) };
            let mut pass = self.begin_frame_pass(&mut enc, &view, label, depth, role);
            pass.set_bind_group(0, &self.bind, &[]);
            self.draw_over_the_world(&mut pass, depths_read.world);
            self.draw_panorama(&mut pass);
            if holds_hand {
                self.encode_hand_and_interface(&mut pass, post);
            }
        }
        // Outline of the glowing entities (visible through blocks): coloured silhouettes, edge and blur, or what the packs
        // put in their place. Laid over the image after the hand (`encode_outline`).
        if let Some(e) = self.entities.as_ref().filter(|_| glow) {
            self.entity_outline.ensure(&self.device, (self.config.width, self.config.height));
            if let Some((target, outline)) = self.entity_outline.targets() {
                {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("glowing entity silhouettes"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: target,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        timestamp_writes: self.stamp("glowing entity silhouettes", Role::Inner),
                        ..Default::default()
                    });
                    pass.set_bind_group(0, &self.bind, &[]);
                    if !self.pack_draws(Family::Entities, Layer::Silhouettes, &mut pass) {
                        e.draw_glow(&mut pass);
                    }
                }
                let images = GameImages { depth: Some(&self.depth), hand_depth: None, outline: Some((target, outline)) };
                let (device, queue, up, timer) = (&self.device, &self.queue, &mut self.up, self.timer.as_ref());
                let drawn = self.pack_effects.as_mut().map_or(Drawn::Ours, |packs| {
                    packs.outline(device, queue, up, &mut enc, (&frame.texture, &view), &values, images, timer)
                });
                if drawn == Drawn::Ours {
                    self.entity_outline.process(&mut enc, timer);
                }
                self.entity_outline.show(drawn == Drawn::Nobody);
            }
        }
        // Screen effects (`miscellaneous.md` § 6.2): after the world, the hand and everything drawn over it
        // (fire, water, totem, 3D crosshair), then the glowing outlines, before the interface; the hand then has its own
        // pass, and its own depth if an effect reads the one of the frame. The world icon is taken before the outlines.
        let cleared_depth = wgpu::Operations { load: wgpu::LoadOp::Clear(DEPTH_CLEAR), store: wgpu::StoreOp::Discard };
        if post {
            let kept_depth = wgpu::Operations { load: wgpu::LoadOp::Clear(DEPTH_CLEAR), store: wgpu::StoreOp::Store };
            {
                let (target, depth) = match &self.hand_depth {
                    Some(apart) => (apart, kept_depth),
                    None => (&self.depth, cleared_depth),
                };
                let mut pass = self.begin_pass_with_depth(&mut enc, &view, target, "main", depth, Role::Inner);
                self.encode_hand_and_screen_effects(&mut pass);
            }
            if let Some(file) = world_icon.take() {
                self.encode_world_icon_copy(&mut enc, &frame.texture, file);
            }
            if glow {
                // The outlines have no use for the depth: left as it is.
                let depth = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
                let mut pass = self.begin_frame_pass(&mut enc, &view, "entity outline", depth, Role::Inner);
                self.encode_outline(&mut pass);
            }
            let hand_depth = self.hand_depth.as_ref();
            // The depth of the hand over the world's: a program of the packs writes it there, or ours reads both.
            let laid = self.pack_effects.as_ref().zip(hand_depth).is_some_and(|(packs, hand)| {
                packs.copies.lay_hand_depth(&self.device, &mut enc, hand, &self.depth)
            });
            let images =
                GameImages { depth: Some(&self.depth), hand_depth: hand_depth.filter(|_| !laid), outline: None };
            let blur = &mut self.blur;
            let totem = self.entities.as_ref().is_some_and(|e| e.totem_drawn());
            let lights = if totem { directions(items_3d_lights()) } else { values.lights };
            let values = FrameValues { lights, fog: None, ..values };
            self.post_fx.run(
                &self.device,
                &self.queue,
                &mut self.up,
                &mut enc,
                &frame.texture,
                &view,
                &effects,
                blur,
                self.post_blur,
                self.pack_effects.as_mut().map(|packs| (packs, &values, images)),
                self.timer.as_ref(),
            );
        }
        // Consumed: kept for F3 (nothing was applied without `post`), the list of the frame before
        // goes back emptied for the next one.
        if !post {
            effects.clear();
        }
        std::mem::swap(&mut effects, &mut self.applied_effects);
        effects.clear();
        self.post_effects = effects;
        if hand_pass == HandPass::Own {
            // First-person hand (`hand-camera.md` § 1.2): depth cleared (the hand is
            // always in front of the world), own projection; then the interface.
            let role = if last_pass { Role::Last } else { Role::Inner };
            match world_icon {
                None => {
                    let mut pass = self.begin_frame_pass(&mut enc, &view, "hand and interface", cleared_depth, role);
                    self.encode_hand_and_interface(&mut pass, post);
                }
                Some(file) => self.encode_hand_icon_and_interface(&mut enc, &view, &frame.texture, file, role),
            }
        }
        // Menu background: blur of everything that precedes, then the rest of the interface (depth cleared).
        if let Some(radius) = blur_radius {
            // No image copy possible: interface without blur.
            if self.can_capture {
                let (device, queue, up, timer) = (&self.device, &self.queue, &mut self.up, self.timer.as_ref());
                let values = FrameValues { lights: directions(items_3d_lights()), fog: None, ..values };
                let drawn = self.pack_effects.as_mut().map_or(Drawn::Ours, |packs| {
                    packs.menu_blur(device, queue, up, &mut enc, (&frame.texture, &view), &values, timer)
                });
                if drawn == Drawn::Ours {
                    self.blur.run(device, queue, up, &mut enc, &frame.texture, &view, radius, timer);
                }
            }
            let mut pass =
                self.begin_frame_pass(&mut enc, &view, "interface after the blur", cleared_depth, Role::Last);
            self.gui.draw_among_faces(&mut pass, true, self.pack_draws_lists(), |_| {}, |_| {});
        }
        self.drawn = drawn;
        // End of the measurement; the capture copy that follows is not part of it (intended).
        if let Some(t) = &mut self.timer {
            t.end(&mut enc);
        }
        let readback = self.encode_capture_copy(&mut enc, &frame.texture);
        crate::present_watch::during(Stage::Submit, || self.up.submit(&self.queue, enc.finish()));
        if world_icon_copied {
            self.map_world_icon();
        }
        let s = self.up.take_stats();
        crate::perf_log::gpu_writes(s.writes, s.transits, s.bytes);
        crate::perf_log::counter("gpu_copies_per_frame", s.copies);
        crate::perf_log::counter("gpu_command_buffers_per_frame", s.command_buffers);
        self.cpu_ms_sum += t_cpu.elapsed().as_secs_f64() * 1e3;
        self.cpu_frames += 1;
        if let Some(t) = &mut self.timer {
            t.after_submit();
        }
        // Read callbacks handled at the next submit (wgpu picks up finished work there).
        if !self.no_poll {
            // Watched as a GPU wait: the poll also frees the finished work's resources, a spike suspect.
            let _ = crate::present_watch::during(Stage::GpuWait, || self.device.poll(wgpu::PollType::Poll));
        }
        for (to, copy) in readback {
            self.deliver_capture(to, copy);
        }
        self.window.pre_present_notify();
        let acquire_next = rc_data::opt_switch!("RUSTCRAFT_OPT_ACQUIRE_BEFORE_INPUT");
        self.surface.present(&self.queue, frame, acquire_next);
        true
    }

    /// Puts the shaders of the packs on the card, if they replace something that is drawn their way, with the images they
    /// read. Gives the programs of the packs that it does not draw with.
    pub fn load_pack_shaders(
        &mut self,
        shaders: Option<&PackShaderSources>,
        images: Option<PackImages>,
        assets: &rc_assets::Assets,
        tables: &Arc<rc_mesh::blocks::Tables>,
    ) -> BTreeSet<String> {
        let made = shaders.map(|s| PackShaders::new(&self.device, s, self.config.format, pipelines::DRAWN));
        let (mut packs, mut left_out) = made.unwrap_or_default();
        let PackImages { atlases, settings, alone } = images.unwrap_or_default();
        if let (Some(packs), Some(shaders)) = (&mut packs, shaders) {
            let card = (&self.device, &self.queue);
            left_out.extend(packs.load_atlases(card, &shaders.replaced, atlases, settings));
            packs.load_images(card, assets);
            packs.load_terrain(&self.device, tables);
        }
        self.pack_shaders = packs.filter(|packs| !packs.families.is_empty());
        self.packs_draw_stages = self.pack_shaders.as_ref().is_some_and(PackShaders::draw_stages);
        let drawn = |family| self.pack_shaders.as_ref().is_some_and(|packs| packs.families.contains_key(&family));
        let given = [Family::Interface, Family::InterfaceText, Family::Portals, Family::WorldText].map(drawn);
        let atlases = self.pack_shaders.as_ref().and_then(|packs| packs.atlases.as_ref());
        self.gui.give_to_packs(&self.queue, &alone, atlases, given);
        left_out
    }

    fn atlas_settings(&self, options: &Options) -> rc_pack_shaders::AtlasSettings {
        atlas::settings(options, self.device.limits().max_texture_dimension_2d)
    }

    /// One more tick for the animated images of the atlases that the shaders of the packs read, if there are any.
    pub fn animate_pack_atlases(&mut self) {
        if let Some(packs) = &mut self.pack_shaders {
            packs.tick(&self.device, &self.queue);
        }
    }

    /// Makes these atlases again if the player changed what they are made with. `true`: the terrain was written out for
    /// the ones before, it has to be meshed again.
    pub fn follow_atlas_options(&mut self, assets: &rc_assets::Assets, options: &Options) -> bool {
        if self.pack_shaders.is_none() {
            return false;
        }
        let settings = self.atlas_settings(options);
        let Some(PackShaders { atlases: Some(atlases), terrain, .. }) = &mut self.pack_shaders else { return false };
        match atlases.follow((&self.device, &self.queue), assets, settings) {
            Ok(true) => {
                self.gui.follow_atlases(atlases);
                terrain.as_mut().is_some_and(|terrain| terrain.follow(atlases))
            }
            Ok(false) => false,
            Err(why) => {
                eprintln!("atlases for the shaders of packs: left as they are: {why}");
                false
            }
        }
    }

    /// What writes the meshes out for the shaders of the packs, if they draw the terrain.
    pub fn expander(&self) -> Option<Arc<Expander>> {
        Some(self.pack_shaders.as_ref()?.terrain.as_ref()?.expander.clone())
    }

    /// Light levels of a tick, 16 × 16 RGBA8 (row = sky level), and what they were computed from.
    pub fn set_lightmap(&mut self, input: rc_env::LightmapInput, rgba: &[u8]) {
        if self.pack_shaders.as_mut().is_some_and(|packs| packs.takes_light(input)) {
            return;
        }
        self.queue.write_texture(
            self.lightmap.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64), rows_per_image: Some(16) },
            self.lightmap.size(),
        );
        if let Some(colors) = &self.lightmap_colors {
            self.queue.write_buffer(colors, 0, rgba);
        }
    }

    /// Something hides the water of the frame: the inside of a boat, ours or of a pack.
    pub(super) fn hides_water(&self) -> bool {
        self.pack_shaders.as_ref().is_some_and(PackShaders::hides_our_water)
            || self.entities.as_ref().is_some_and(|e| e.has_water_mask())
    }

    /// The inside of the boats, in the depth of a pass without colours. Leaves the camera of the world in group 0.
    pub(super) fn draw_water_mask(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(packs) = &self.pack_shaders {
            packs.hide_water(pass);
        }
        pass.set_bind_group(0, &self.bind, &[]);
        if let Some(e) = &self.entities {
            e.draw_water_mask(pass);
        }
    }

    fn improves_transparency(&self) -> bool {
        self.improved_transparency && self.oit_ok
    }

    /// Draws this part of `family` with the shaders of the packs; `false`, and nothing done, if our own draw it. Leaves
    /// the camera of the world in group 0. [`Layer::Blended`] comes with [`Layer::Solid`].
    pub(super) fn pack_draws(&self, family: Family, layer: Layer, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let drawn = self.drawn_by_packs(family);
        if let Some(packs) = self.pack_shaders.as_ref().filter(|_| drawn) {
            packs.draws.replay(family, layer, pass);
            if layer == Layer::Solid {
                packs.draws.replay(family, Layer::Blended, pass);
            }
            pass.set_bind_group(0, &self.bind, &[]);
        }
        drawn
    }

    /// The texts of the debug displays that nothing hides. The game has emptied the depth before them: they are put in
    /// front of all that it holds.
    pub(super) fn packs_draw_front_texts(&self, pass: &mut wgpu::RenderPass<'_>) -> bool {
        if !self.drawn_by_packs(Family::WorldText) {
            return false;
        }
        let whole = PassViewport::full((self.config.width, self.config.height));
        whole.with_depth(1.0, 1.0).set(pass);
        self.pack_draws(Family::WorldText, Layer::OnTop, pass);
        whole.set(pass);
        true
    }

    /// Starts the texts of the world of a frame, before anything lays one out: the shaders of the packs or our own draw
    /// them all.
    pub fn begin_world_texts(&mut self) {
        self.gui.begin_world_texts(self.drawn_by_packs(Family::WorldText));
    }

    fn pack_draws_lists(&self) -> Option<&Draws> {
        self.pack_shaders.as_ref().map(|packs| &packs.draws)
    }

    /// Same for the traces always in front. The programs of the packs test the depth, as in the game, which has emptied
    /// it by then: here they are put in front of everything, and one trace over another by their order.
    pub(super) fn packs_draw_front_lines(&self, pass: &mut wgpu::RenderPass<'_>) -> bool {
        if !self.drawn_by_packs(Family::Lines) {
            return false;
        }
        // The hand has its own pass then: this one has the whole range of depths.
        let whole = PassViewport::full((self.config.width, self.config.height));
        whole.with_depth(1.0, 1.0).set(pass);
        self.pack_draws(Family::Lines, Layer::Front, pass);
        whole.set(pass);
        true
    }

    pub(super) fn drawn_by_packs(&self, family: Family) -> bool {
        self.pack_shaders.as_ref().is_some_and(|packs| packs.family(family).is_some())
    }

    fn draw_panorama(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(p) = self.panorama.as_ref().filter(|_| self.show_panorama) else { return };
        if !self.pack_draws(Family::Panorama, Layer::Front, pass) {
            p.draw_cube(pass);
        }
        // Otherwise it is the first thing of the interface.
        if !self.gui.records_game_faces() {
            p.draw_veil(pass);
        }
    }

    /// Pass over the frame image as drawn so far and the depth target (`depth`), timed as `label`.
    fn begin_frame_pass<'e>(
        &self,
        enc: &'e mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        label: &'static str,
        depth: wgpu::Operations<f32>,
        role: Role,
    ) -> wgpu::RenderPass<'e> {
        self.begin_pass_with_depth(enc, view, &self.depth, label, depth, role)
    }

    /// The same with another depth target.
    fn begin_pass_with_depth<'e>(
        &self,
        enc: &'e mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_target: &wgpu::TextureView,
        label: &'static str,
        depth: wgpu::Operations<f32>,
        role: Role,
    ) -> wgpu::RenderPass<'e> {
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_target,
                depth_ops: Some(depth),
                stencil_ops: None,
            }),
            timestamp_writes: self.stamp(label, role),
            ..Default::default()
        })
    }

    /// First-person hand (`hand-camera.md` § 1.2) with its own projection, unless the screen effects
    /// (`post`) drew it before them; screen effects and camera overlays, totem animation, 3D
    /// crosshair, glowing outlines, then the interface. The depth holds nothing of the world in front of them:
    /// cleared, or the world kept in its own share behind theirs ([`HandPass::InWorldPass`]).
    fn encode_hand_and_interface(&self, pass: &mut wgpu::RenderPass<'_>, post: bool) {
        if !post {
            self.encode_hand_and_screen_effects(pass);
            self.encode_outline(pass);
        }
        self.encode_interface(pass);
    }

    /// Glowing entities in the world shown. The panorama covers the world, and out of a world the entities of the last
    /// one are still there.
    fn shows_glow(&self) -> bool {
        !self.show_panorama && self.entities.as_ref().is_some_and(|e| e.has_glow())
    }

    /// Outlines of the glowing entities laid over the frame, by our program or by the one of the packs.
    fn encode_outline(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.shows_glow() {
            return;
        }
        let of_a_pack = self.pack_effects.as_ref().zip(self.entity_outline.shown()).is_some_and(|(packs, image)| {
            packs.copies.draw(FullScreen::Outline, &self.device, pass, image)
        });
        if !of_a_pack {
            self.entity_outline.composite(pass);
        }
    }

    /// The frame of a world icon: [`Self::encode_hand_and_interface`] cut in two passes around the
    /// copy of the image, which the game takes after the world and the hand, before the glowing outlines
    /// and the interface.
    /// The depth the hand leaves is kept for the interface (its models test it as in one pass).
    fn encode_hand_icon_and_interface(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        frame_texture: &wgpu::Texture,
        file: std::path::PathBuf,
        role: Role,
    ) {
        let kept_depth = wgpu::Operations { load: wgpu::LoadOp::Clear(DEPTH_CLEAR), store: wgpu::StoreOp::Store };
        {
            let mut pass = self.begin_frame_pass(enc, view, "hand", kept_depth, Role::Inner);
            self.encode_hand_and_screen_effects(&mut pass);
        }
        self.encode_world_icon_copy(enc, frame_texture, file);
        let loaded_depth = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Discard };
        let mut pass = self.begin_frame_pass(enc, view, "interface", loaded_depth, role);
        self.encode_outline(&mut pass);
        self.encode_interface(&mut pass);
    }

    /// The part of [`Self::encode_hand_and_interface`] the world image holds: hand, screen effects,
    /// totem animation, 3D crosshair. Nothing under the panorama, which is already drawn and covers them all: out of a
    /// world, those of the last one are still there.
    fn encode_hand_and_screen_effects(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.show_panorama {
            return;
        }
        if self.view.hand
            && let Some(e) = &self.entities
        {
            pass.set_bind_group(0, &self.hand_bind, &[]);
            self.draw_entities(e, (1, Half::Both), &self.hand_bind, pass);
            // Names of the held map's decorations, same camera.
            if !self.pack_draws(Family::WorldText, Layer::Hand(Phase::Translucent), pass) {
                self.text_displays.draw_hand(pass);
            }
        }
        // Screen effects over the hand (the camera overlays, between vignette and crosshair, come
        // with the interface, under the menu blur like the rest of the HUD).
        if let Some(o) = self.overlays.as_ref() {
            o.draw_screen(pass);
        }
        // Totem animation: over the screen effects (fire, water, block), fixed lights.
        if self.view.hand
            && let Some(e) = &self.entities
        {
            pass.set_bind_group(0, &self.totem_bind, &[]);
            self.draw_entities(e, (2, Half::Both), &self.totem_bind, pass);
        }
        // 3D crosshair (F3): camera of the totem, whether the hand is shown or not (hand field, without fog, sway or
        // shake: it stays centred and only turns with the camera), hidden by the hand in front of it,
        // under the interface.
        if self.debug_lines.has(crate::debug_render::Layer::Crosshair)
            && !self.pack_draws(Family::Lines, Layer::Crosshair, pass)
        {
            pass.set_bind_group(0, &self.totem_bind, &[]);
            self.debug_lines.draw(pass, crate::debug_render::Layer::Crosshair);
        }
    }

    /// The interface of [`Self::encode_hand_and_interface`]: camera overlays, then the screens and
    /// the HUD with their models.
    fn encode_interface(&self, pass: &mut wgpu::RenderPass<'_>) {
        // Like the hand, not over the panorama.
        let overlays = self.overlays.as_ref().filter(|_| !self.show_panorama);
        self.gui.draw_among_faces(
            pass,
            false,
            self.pack_draws_lists(),
            |p| {
                if let Some(o) = overlays {
                    o.draw_gui(p);
                }
            },
            |p| self.draw_models_of_screens(p),
        );
    }

    fn draw_models_of_screens(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(e) = &self.entities {
            pass.set_bind_group(0, &self.gui_bind, &[]);
            self.draw_entities(e, (3, Half::Both), &self.gui_bind, pass);
        }
    }

    /// Sky of the frame at its place in the world pass ([`encode_sky`], [`encode_sky_behind_terrain`]);
    /// group 0 holds the world camera before and after.
    pub(super) fn draw_sky(&self, pass: &mut wgpu::RenderPass<'_>, sky: WorldSky) {
        if sky.drawn {
            pass.set_pipeline(&self.sky_image);
            pass.draw(0..3, 0..1);
            return;
        }
        if self.pack_draws(Family::Sky, Layer::Solid, pass) {
            return;
        }
        match self.sky.order() {
            SkyOrder::BeforeTerrain => encode_sky(pass, &self.sky_pipeline, &self.sky, &self.bind, sky.parts),
            SkyOrder::AfterOpaque => encode_sky_behind_terrain(pass, &self.sky_pipeline, &self.sky, &self.bind, sky),
        }
    }

    /// Distance from `eye` (frame of the world camera), in blocks, of the farthest fog-piercing
    /// draw the frame uploaded (`fog_cull`): 0 without one. The world border wall, the debug
    /// faces and points and what the packs draw are not measured: infinite as soon as one is drawn.
    fn farthest_fog_piercing_draw(&self, eye: glam::Vec3) -> f64 {
        let of_packs = self.pack_shaders.as_ref().is_some_and(PackShaders::draw_the_world);
        if of_packs || !self.weather.wall.order.is_empty() || self.debug_lines.draws_without_fog() {
            return f64::INFINITY;
        }
        let additive_entities = self.entities.as_ref().map_or(0.0, |entities| entities.farthest_additive_draw());
        f64::from(additive_entities.max(self.cracks.farthest_vertex(eye)))
    }

    /// Rebuilds the draw lists of the frame (visible columns from the farthest to the nearest, runs
    /// of sections in the field, batches and commands, `lists`) and sends the indirect commands;
    /// returns the columns and faces drawn. `t_vis`: start of the frame's visibility work.
    fn rebuild_draw_lists(
        &mut self,
        planes: &[glam::Vec4; 6],
        origin: [i32; 2],
        eye: [f64; 3],
        min_y: i32,
        sections: i32,
        t_vis: Instant,
    ) -> (usize, u64) {
        let t_lists = Instant::now();
        let input = lists::ListIn {
            columns: &self.columns,
            reached: self.drawn_sections.sections(&self.reached),
            planes,
            origin,
            eye,
            min_y,
            sections,
            face_vertices: self.shader_opts.face_vertices(),
            split_draws: self.split_draws,
            sections_generation: self.drawn_sections.generation(),
            columns_rev: self.columns_rev,
        };
        let vis_ms = &mut self.vis_ms;
        let ordered = || *vis_ms = t_vis.elapsed().as_secs_f64() * 1e3;
        if let Some(terrain) = self.pack_shaders.as_mut().and_then(|packs| packs.terrain.as_mut()) {
            terrain.begin_lists();
            let mut faces = 0;
            let paths = lists::ListPaths::from_switches();
            let columns = lists::each_section_in_field(&input, &mut self.lists, paths, ordered, |column, key, section| {
                let Some(place) = column.in_pack else { return };
                let starts = column.fluid_starts.each_ref().map(Vec::as_slice);
                faces += u64::from(terrain.list(key, place, starts, section, min_y));
            });
            terrain.end_lists((&self.queue, &mut self.up));
            crate::perf_log::list_stage(ListStage::Lists, t_lists.elapsed());
            return (columns, faces);
        }
        // On this thread: only the slices of the parallel path go to the list pool, this thread
        // taking slices too.
        let drawn = lists::build(&input, &mut self.lists, lists::ListPaths::from_switches(), ordered);
        let (reused, rebuilt) = self.lists.column_command_reuse();
        crate::perf_log::counter("terrain_column_commands_reused_per_frame", reused);
        crate::perf_log::counter("terrain_column_commands_rebuilt_per_frame", rebuilt);
        let (batches, args) = (&self.lists.batches, &self.lists.args);
        crate::perf_log::list_stage(ListStage::Lists, t_lists.elapsed());
        let t_send = Instant::now();
        // Indexed faces: indexed commands of each batch of block faces, split;
        // only the instanced commands of the fluids remain, grouped.
        let (mut indexed_draw_args, mut fluid_draw_args) =
            (std::mem::take(&mut self.indexed_draw_args), std::mem::take(&mut self.fluid_draw_args));
        indexed_draw_args.clear();
        fluid_draw_args.clear();
        self.indexed_batch_ranges.clear();
        if self.shader_opts.faceidx {
            for &(_, fluid, _, first, count) in batches {
                let cmds = &args[first as usize..(first + count) as usize];
                if fluid {
                    self.indexed_batch_ranges.push((fluid_draw_args.len() as u32, count));
                    fluid_draw_args.extend_from_slice(cmds);
                } else {
                    let at = indexed_draw_args.len() as u32;
                    indexed_args(cmds, &mut indexed_draw_args);
                    self.indexed_batch_ranges.push((at, indexed_draw_args.len() as u32 - at));
                }
            }
        }
        // Commands sent: with `RUSTCRAFT_OPT_ARGSKIP`, only the range that differs from what the
        // buffer already holds (unless a new buffer).
        let skip = lists::args_skip();
        let instanced: &[DrawArgs] = if self.shader_opts.faceidx { &fluid_draw_args } else { args };
        if self.indirect_ok && !instanced.is_empty() {
            let bytes = std::mem::size_of_val(instanced) as u64;
            let mut fresh = !skip;
            if self.indirect.size() < bytes {
                self.indirect = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("indirect commands"),
                    size: bytes.next_power_of_two(),
                    usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                fresh = true;
            }
            let range =
                if fresh { Some(0..instanced.len()) } else { lists::changed_range(&self.sent_args, instanced) };
            if let Some(r) = range {
                let at = (r.start * std::mem::size_of::<DrawArgs>()) as u64;
                self.up.write(&self.queue, &self.indirect, at, bytemuck::cast_slice(&instanced[r]));
            }
            if skip {
                self.sent_args.clear();
                self.sent_args.extend_from_slice(instanced);
            }
        }
        if self.shader_opts.faceidx {
            let need = indexed_draw_args.iter().map(|a| a.first_instance + 1).max().unwrap_or(0);
            if need > self.face_ids.1 {
                let n = need.next_power_of_two();
                self.face_ids = (identity_buffer(&self.device, n), n);
            }
            if self.indirect_ok && !indexed_draw_args.is_empty() {
                let bytes = (indexed_draw_args.len() * std::mem::size_of::<DrawIndexedArgs>()) as u64;
                let mut fresh = !skip;
                if self.indirect_idx.size() < bytes {
                    self.indirect_idx = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("indirect indexed commands"),
                        size: bytes.next_power_of_two(),
                        usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    fresh = true;
                }
                let range = if fresh {
                    Some(0..indexed_draw_args.len())
                } else {
                    lists::changed_range(&self.sent_indexed_draw_args, &indexed_draw_args)
                };
                if let Some(r) = range {
                    let at = (r.start * std::mem::size_of::<DrawIndexedArgs>()) as u64;
                    self.up.write(
                        &self.queue,
                        &self.indirect_idx,
                        at,
                        bytemuck::cast_slice(&indexed_draw_args[r]),
                    );
                }
                if skip {
                    self.sent_indexed_draw_args.clear();
                    self.sent_indexed_draw_args.extend_from_slice(&indexed_draw_args);
                }
            }
        }
        (self.indexed_draw_args, self.fluid_draw_args) = (indexed_draw_args, fluid_draw_args);
        crate::perf_log::list_stage(ListStage::CommandSubmit, t_send.elapsed());
        drawn
    }

    /// More than `n` sections of the last walk, in sight, hold something to draw: the game's count
    /// of drawn sections before it takes a world icon (here without the field-of-view test). Stops
    /// at the first section past `n`; read at most once a second until the icon exists.
    pub fn drawn_sections_exceed(&self, n: usize) -> bool {
        let mut count = 0;
        let mut column: Option<((i32, i32), rc_mesh::wire::Sections)> = None;
        // Sorted by column then height: each column's drawable sections are read once.
        for &(x, sy, z) in self.drawn_sections.sections(&self.reached) {
            let drawable = match column {
                Some((key, d)) if key == (x, z) => d,
                _ => {
                    let d = self.columns.get(&(x, z)).map(lists::drawable_sections).unwrap_or_default();
                    column = Some(((x, z), d));
                    d
                }
            };
            if usize::try_from(sy).is_ok_and(|s| drawable.contains(s)) {
                count += 1;
                if count > n {
                    return true;
                }
            }
        }
        false
    }

    /// Terrain batches and indirect commands drawn by this frame (perf log).
    fn count_terrain_draws(&self) {
        let commands = if self.shader_opts.faceidx {
            self.indexed_draw_args.len() + self.fluid_draw_args.len()
        } else {
            self.lists.args.len()
        };
        crate::perf_log::counter("terrain_batches_per_frame", self.lists.batches.len() as u64);
        crate::perf_log::counter("terrain_commands_per_frame", commands as u64);
    }

    /// Connectivity snapshot of the current columns for a walk task (`walk_inputs::VisSnapshotStore`).
    fn remake_vis_snapshot(&mut self) -> VisSnapshot {
        let started = Instant::now();
        let (columns, empty, unmeshed) = (&self.columns, &self.empty_vis, &self.unmeshed);
        let connectivity = |k| walk_connectivity(columns, empty, unmeshed, k).cloned();
        // Every loaded column once, by the same precedence as `walk_connectivity`: a mesh first.
        let all = || {
            let mut all: hashbrown::HashMap<_, _> = unmeshed.iter().map(|(&k, v)| (k, v.clone())).collect();
            all.extend(empty.iter().map(|(&k, v)| (k, v.clone())));
            all.extend(columns.iter().map(|(&k, c)| (k, c.vis.clone())));
            all
        };
        let snapshot = self.vis_snapshot.remake(self.vis_rev, connectivity, all);
        crate::perf_log::stage_time("us_visibility_snapshot_per_frame", started.elapsed());
        if crate::remesh::checking() && *snapshot != all() {
            eprintln!("[meshcheck] visibility snapshot patched by the uploads differs from one made again");
        }
        snapshot
    }

    /// Takes the result of a walk into use, unless a later walk already is: a walk redone on the
    /// spot for a longer sight limit overtakes the one still running, which then only gives its
    /// buffers back.
    fn apply_walk(&mut self, walk: WalkResult) {
        if walk.launch < self.applied_walk_launch {
            self.graph.get_or_insert(walk.graph);
            return;
        }
        self.applied_walk_launch = walk.launch;
        self.visible_set_age.applied();
        self.graph = Some(walk.graph);
        self.reached = walk.reached;
        self.mark_reached_sections_compiled(walk.sections);
        self.reached_grid = walk.grid;
        self.reached_columns = walk.columns;
        self.reached_sight_limit = walk.sight_limit;
        self.reached_eye = walk.eye;
        self.reached_gen += 1;
        self.graph_ms = walk.ms;
        self.keep_occ_nodes();
    }

    /// The square of compiled sections follows the camera, as the game moves it at the start of its
    /// drawing (`compiled_sections.rs`); the shared history is only written when the square moved.
    /// The terrain's fade of the columns reset is forgotten with them, as the game's.
    fn reposition_compiled_sections(&mut self, square: ColumnSquare) {
        if self.compiled_sections.square() != Some(square) {
            let fade_ring = &mut self.fade_ring;
            Arc::make_mut(&mut self.compiled_sections).reposition(square, |key| fade_ring.forget(key));
        }
    }

    /// The sections the walk in use reached become compiled, as the game's walk makes them
    /// (`compiled_sections.rs`); columns `sections` high. The meshed columns reached start their
    /// terrain fade then if they have none.
    fn mark_reached_sections_compiled(&mut self, sections: i32) {
        let started = Instant::now();
        let (columns, empty) = (&self.columns, &self.empty_vis);
        let meshed = |k| columns.contains_key(&k) || empty.contains_key(&k);
        let compiled = Arc::make_mut(&mut self.compiled_sections);
        let fade_ring = &mut self.fade_ring;
        let unmeshed = self.unmeshed.as_map();
        let birth = |key| fade_ring.birth(key, started);
        compiled.mark_reached(&self.reached, sections.max(0) as usize, meshed, unmeshed, started, birth);
        crate::perf_log::stage_time("us_compiled_sections_per_frame", started.elapsed());
    }
}

/// Depth share of the world when the hand and the interface follow in the same pass
/// ([`HandPass::InWorldPass`]): the world in [0, 0.25], the hand and the interface in [0.25, 1]. A
/// power of two: the world's depths scaled by it keep every bit, and so do their tests and biases.
const WORLD_DEPTH_SHARE: f32 = 0.25;

/// Passes merged into the pass before them (switches read once).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PassMerges {
    /// `RUSTCRAFT_OPT_DEPTH_RANGE_PASS_MERGE`: without improved transparency, the hand and the
    /// interface at the end of the world pass.
    hand_into_world: bool,
    /// `RUSTCRAFT_OPT_AFTER_TRANSPARENCY_PASS_MERGE`: with improved transparency, the hand and the
    /// interface at the end of the pass after the transparency.
    hand_into_after_transparency: bool,
}

impl PassMerges {
    fn from_switches() -> Self {
        PassMerges {
            hand_into_world: rc_data::opt_switch!("RUSTCRAFT_OPT_DEPTH_RANGE_PASS_MERGE"),
            hand_into_after_transparency: rc_data::opt_switch!("RUSTCRAFT_OPT_AFTER_TRANSPARENCY_PASS_MERGE"),
        }
    }
}

/// The pass that draws the hand and the interface in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandPass {
    /// Their own pass, on a cleared depth.
    Own,
    /// The end of the world pass: the world drawn in the depth share [0, `WORLD_DEPTH_SHARE`], the
    /// hand and the interface in the share in front of it, the same relation as a cleared depth
    /// (one transformation for both, so the hand still hides the interface models where it did).
    InWorldPass,
    /// The end of the pass after the transparency, which then clears the depth (what it draws
    /// before them neither tests nor writes it).
    InAfterTransparencyPass,
}

impl HandPass {
    /// The silhouettes of the glowing entities are drawn between the world and the hand, the screen
    /// effects between the hand and the interface: their own pass then; improved transparency reads
    /// the world's depth as it is, so its frames merge with the pass after the transparency only.
    fn of_frame(merges: PassMerges, improved_transparency: bool, glow: bool, screen_effects: bool) -> HandPass {
        if glow || screen_effects {
            return HandPass::Own;
        }
        match improved_transparency {
            false if merges.hand_into_world => HandPass::InWorldPass,
            true if merges.hand_into_after_transparency => HandPass::InAfterTransparencyPass,
            _ => HandPass::Own,
        }
    }
}

/// Parts of the sky a frame draws.
#[derive(Clone, Copy, Debug)]
pub(super) struct SkyParts {
    dome: bool,
    occluder: bool,
    end: bool,
}

impl SkyParts {
    fn of_frame(env: &FrameEnv) -> Self {
        SkyParts { dome: env.dome, occluder: env.occluder.is_some(), end: env.bodies.end.is_some() }
    }
}

/// Viewport of a pass over its whole target, with a depth range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PassViewport {
    size: (u32, u32),
    depth: (f32, f32),
}

impl PassViewport {
    /// The whole target and the whole depth range: the viewport a pass starts with.
    pub(super) fn full(size: (u32, u32)) -> Self {
        PassViewport { size, depth: (0.0, 1.0) }
    }

    fn with_depth(self, min: f32, max: f32) -> Self {
        PassViewport { depth: (min, max), ..self }
    }

    fn set(self, pass: &mut wgpu::RenderPass<'_>) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        pass.set_viewport(0.0, 0.0, w, h, self.depth.0, self.depth.1);
    }
}

/// The sky of a frame and the viewport of the world pass around it.
#[derive(Clone, Copy, Debug)]
pub(super) struct WorldSky {
    parts: SkyParts,
    world_viewport: PassViewport,
    /// Already in its image, which the terrain reads (improved fog): to be put behind the terrain.
    drawn: bool,
}

/// Sky drawn after the opaque terrain ([`SkyOrder::AfterOpaque`]). Through a viewport whose depth
/// range is [0, 0], every sky fragment gets the cleared depth, the farthest: the depth test keeps
/// the sky only where no terrain was drawn and drops the rest before it is shaded. The clipping
/// still uses the vertices' own depth, so the far plane of a short render distance cuts the sky as
/// before and every pixel comes out as when the sky was drawn first. (Vertices put on the far
/// plane by the shader, with the cut redone per fragment, moved the clipping: 61 pixels of the End
/// view of the proof changed.) The world pass's viewport comes back after.
fn encode_sky_behind_terrain(
    pass: &mut wgpu::RenderPass<'_>,
    plain_sky: &wgpu::RenderPipeline,
    sky: &crate::sky::Sky,
    camera: &wgpu::BindGroup,
    frame_sky: WorldSky,
) {
    frame_sky.world_viewport.with_depth(DEPTH_CLEAR, DEPTH_CLEAR).set(pass);
    encode_sky(pass, plain_sky, sky, camera, frame_sky.parts);
    frame_sky.world_viewport.set(pass);
}

/// Sky (docs/specs/sky.md § 1): dome, glow, sun, moon, stars, then what hides the bottom of it,
/// then the End sky. `plain_sky`: pipeline of the dome; `camera`: group 0 of the world
/// camera, bound before the call and again after it.
fn encode_sky(
    pass: &mut wgpu::RenderPass<'_>,
    plain_sky: &wgpu::RenderPipeline,
    sky: &crate::sky::Sky,
    camera: &wgpu::BindGroup,
    parts: SkyParts,
) {
    if parts.dome {
        pass.set_pipeline(plain_sky);
        pass.draw(0..24, 0..1);
        sky.draw_bodies(pass);
        if parts.occluder {
            sky.draw_occluder(pass);
        }
        pass.set_bind_group(0, camera, &[]);
    }
    if parts.end {
        sky.draw_end(pass);
        pass.set_bind_group(0, camera, &[]);
    }
}

/// A visibility walk over the columns of `connectivity` and what the frame reads from it: the
/// work of the background task.
fn walk_task(mut graph: Graph, connectivity: &VisSnapshot, inputs: &WalkInputs, launch: u64) -> WalkResult {
    let started = Instant::now();
    let WalkInputs { eye, min_y, sections, radius, occlusion, sight_limit } = *inputs;
    let column = |x, z| connectivity.get(&(x, z)).map(|v| &v[..]);
    let mut reached = graph.run_within(column, eye, min_y, sections, radius, occlusion, sight_limit).to_vec();
    // Sorted by column then height: the frame draws its series from them in one pass.
    reached.sort_unstable_by_key(|&(x, sy, z)| (x, z, sy));
    // Grid of the sections reached for the entity visibility, made here rather than on the
    // main thread.
    let grid = lists::reach_grid().then(|| lists::ReachGrid::new(&reached));
    // Run of each column, for the meshing's questions about single columns.
    let columns = frustum::reached_column_index().then(|| frustum::ReachedColumns::new(&reached));
    crate::perf_log::graph_work(started.elapsed());
    let ms = started.elapsed().as_secs_f64() * 1e3;
    WalkResult { graph, reached, ms, grid, columns, sight_limit, launch, sections, eye }
}

/// Draw-list work of a frame: the translucent re-sort has its own rotation and runs every frame,
/// so its time is handed to `record_resort` on every frame; the lists are only rebuilt (`rebuild`)
/// when they changed. Returns what `rebuild` gave, if it ran. Generic over the renderer for the test.
fn draw_list_stages<R, T>(
    renderer: &mut R,
    lists_changed: bool,
    resort: impl FnOnce(&mut R),
    rebuild: impl FnOnce(&mut R) -> T,
    record_resort: impl FnOnce(std::time::Duration),
) -> Option<T> {
    let started = Instant::now();
    resort(renderer);
    record_resort(started.elapsed());
    lists_changed.then(|| rebuild(renderer))
}

#[cfg(test)]
#[path = "sky_order_test.rs"]
mod sky_order_tests;

#[cfg(test)]
#[path = "hand_pass_test.rs"]
mod hand_pass_tests;

#[cfg(all(test, windows))]
#[path = "tests_ecarts_sh12_frame.rs"]
mod tests_ecarts_sh12_frame;

#[cfg(test)]
mod tests {
    use super::*;

    /// The re-sort is timed on a frame that keeps its lists (it used to be recorded only on the
    /// frames that rebuilt them); the rebuild does not run then.
    #[test]
    fn translucent_resort_is_timed_on_frames_that_keep_their_lists() {
        let (mut rebuilt, mut resorted, mut recorded) = (false, 0, 0);
        let out = draw_list_stages(&mut rebuilt, false, |_| resorted += 1, |r| *r = true, |_| recorded += 1);
        assert!(out.is_none() && !rebuilt, "the lists must not be rebuilt when they did not change");
        assert_eq!((resorted, recorded), (1, 1), "re-sort of a frame without rebuild not run or not recorded");
    }

    /// A frame whose lists changed rebuilds them and returns what the rebuild gave.
    #[test]
    fn changed_lists_are_rebuilt() {
        let (mut rebuilt, mut recorded) = (0, 0);
        let rebuild = |r: &mut i32| {
            *r += 1;
            7
        };
        let out = draw_list_stages(&mut rebuilt, true, |_| {}, rebuild, |_| recorded += 1);
        assert_eq!((out, rebuilt, recorded), (Some(7), 1, 1));
    }

    const MERGE_ALL: PassMerges = PassMerges { hand_into_world: true, hand_into_after_transparency: true };
    const MERGE_NONE: PassMerges = PassMerges { hand_into_world: false, hand_into_after_transparency: false };

    /// The hand and the interface join the pass before them only when nothing comes between: the
    /// world pass without improved transparency, the pass after the transparency with it; their own
    /// pass with glowing outlines or screen effects, and with the switches off.
    #[test]
    fn hand_joins_the_pass_before_it_only_when_nothing_comes_between() {
        use HandPass::*;
        for (oit, glow, effects, merged) in [
            (false, false, false, InWorldPass),
            (true, false, false, InAfterTransparencyPass),
            (false, true, false, Own),
            (false, false, true, Own),
            (true, true, false, Own),
            (true, false, true, Own),
        ] {
            let case = format!("oit {oit}, glow {glow}, effects {effects}");
            assert_eq!(HandPass::of_frame(MERGE_ALL, oit, glow, effects), merged, "{case}");
            assert_eq!(HandPass::of_frame(MERGE_NONE, oit, glow, effects), Own, "{case}, switches off");
        }
        let world_only = PassMerges { hand_into_after_transparency: false, ..MERGE_ALL };
        assert_eq!(HandPass::of_frame(world_only, true, false, false), Own);
        let transparency_only = PassMerges { hand_into_world: false, ..MERGE_ALL };
        assert_eq!(HandPass::of_frame(transparency_only, false, false, false), Own);
    }

    /// The pass merges, the sky after the opaque terrain and the depth paths are on unless set to 0.
    #[test]
    fn new_pass_switches_are_on_by_default() {
        let merges = PassMerges::from_switches();
        assert!(merges.hand_into_world || rc_data::env_flag!("RUSTCRAFT_OPT_DEPTH_RANGE_PASS_MERGE"));
        let after_transparency = rc_data::env_flag!("RUSTCRAFT_OPT_AFTER_TRANSPARENCY_PASS_MERGE");
        assert!(merges.hand_into_after_transparency || after_transparency);
        let sky_set = rc_data::env_flag!("RUSTCRAFT_OPT_SKY_AFTER_OPAQUE");
        assert!(SkyOrder::from_switch() == SkyOrder::AfterOpaque || sky_set);
        let depth = super::super::surface::DepthPaths::from_switches();
        assert!(depth.discard_unread || rc_data::env_flag!("RUSTCRAFT_OPT_DEPTH_DISCARD"));
        assert!(depth.sampled_only_when_read || rc_data::env_flag!("RUSTCRAFT_OPT_DEPTH_NO_SAMPLING"));
    }

    /// A shader that writes its own depth escapes the viewport's depth range: the hand drawn in the
    /// world pass's share in front of the world, and the sky put at the farthest depth, rely on no
    /// shader of these passes doing so. Only the passes of improved transparency write it.
    #[test]
    fn only_the_transparency_passes_write_their_own_depth() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut writers = Vec::new();
        let mut todo = vec![dir];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
                let path = entry.expect("directory entry").path();
                if path.is_dir() {
                    todo.push(path);
                } else if path.extension().is_some_and(|ext| ext == "wgsl")
                    && std::fs::read_to_string(&path).expect("shader").contains("frag_depth")
                {
                    writers.push(path.file_name().expect("file name").to_string_lossy().into_owned());
                }
            }
        }
        writers.sort();
        let of_transparency = ["clouds_oit.wgsl", "oit_bounds_compact.wgsl", "oit_bounds_rgba.wgsl", "oit_passes.wgsl"];
        assert_eq!(writers, of_transparency, "a shader writes its own depth: judge it against the depth shares");
    }

    /// The world's depth share is a power of two: its depths scale without losing a bit.
    #[test]
    fn world_depth_share_scales_depths_exactly() {
        assert_eq!(WORLD_DEPTH_SHARE.to_bits() & 0x007f_ffff, 0, "not a power of two");
        for depth in [1.0f32, 0.5, 0.123_456_79, 1e-4, 3.3e-7] {
            assert_eq!((depth * WORLD_DEPTH_SHARE) / WORLD_DEPTH_SHARE, depth);
        }
    }
}
