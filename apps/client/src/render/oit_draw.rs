//! Improved transparency: preparation of its targets and pipelines, the staged passes of the translucent
//! elements, and the composition over the solids pass.

use glam::Mat4;

use super::Renderer;
use super::pipelines::instance_layout;
use crate::debug_render::GatheredByPacks;
use crate::gpu_time::Role;
use crate::pack_shaders::copies::FullScreen;
use crate::pack_shaders::draws::Layer;
use crate::pack_shaders::pipelines::Family;

impl Renderer {
    /// Improved transparency: full-screen passes, targets at the frame size, pipelines of the
    /// families (made once), frame projection.
    pub(super) fn prepare_oit(&mut self, proj: Mat4) {
        let packs = self.pack_effects.as_ref().map(|packs| &packs.copies).filter(|copies| copies.of_transparency());
        let oit = self.oit.get_or_insert_with(|| {
            eprintln!("improved transparency: passes prepared");
            let mut options = crate::oit::Options::from_switches();
            // The programs of the packs that write or read the bounds lay them out the way of the game.
            options.compact_bounds &= packs.is_none() && !self.packs_draw_stages;
            crate::oit::Oit::with_options(&self.device, self.config.format, options)
        });
        oit.ensure(&self.device, (self.config.width, self.config.height), &self.depth);
        oit.copies_of_packs = packs.map_or_else(Default::default, |packs| {
            let copy = |copy, image: &_| packs.bound(copy, &self.device, image);
            let [first, last] = oit.coefficients();
            // Only two of the four are used, like in the game.
            let gathered = [first, last, first, last, oit.bounds(), oit.accumulation()];
            crate::oit::CopiesOfPacks {
                bounds: copy(FullScreen::Bounds, oit.bounds()),
                cloud_depth: copy(FullScreen::CloudDepth, &self.depth),
                water_depth: copy(FullScreen::WaterDepth, &self.depth),
                cull: copy(FullScreen::Cull, oit.bounds()),
                composite: packs.bound_to(FullScreen::Composite, &self.device, &gathered),
            }
        });
        oit.set_projection(&mut self.up, &self.queue, proj);
        if self.terrain_oit.is_none() {
            self.terrain_oit = Some(terrain_oit_sets(
                &self.device,
                &oit.layouts,
                &self.terrain_res.layout,
                &self.column_layout,
                self.formats.entries().0,
                self.shader_opts,
            ));
        }
        self.sky.ensure_oit(&self.device, &oit.layouts);
        self.particles.ensure_oit(&self.device, &oit.layouts);
        self.weather.ensure_oit(&self.device, &oit.layouts);
        if let Some(e) = &mut self.entities {
            e.ensure_oit(&self.device, &oit.layouts);
        }
        self.tags.ensure_oit(&self.device, &oit.layouts);
        self.text_displays.ensure_oit(&self.device, &oit.layouts);
        self.outline.ensure_oit(&self.device, &oit.layouts);
        self.block_fx.ensure_oit(&self.device, &oit.layouts);
        self.cracks.ensure_oit(&self.device, &oit.layouts);
        self.debug_lines.ensure_oit(&self.device, &oit.layouts);
    }

    /// End of the world, after the weather and the border, or after the composition of the improved
    /// transparency. Like the game: see-through texts, then "always in front" traces, these over the depth of the world if
    /// an effect of a pack reads it (`depth_read`; the hand then has its own pass).
    pub(super) fn draw_over_the_world(&self, pass: &mut wgpu::RenderPass<'_>, depth_read: bool) {
        if !self.pack_draws(Family::WorldText, Layer::Front, pass) {
            for turn in 0..self.tags.turns() {
                self.tags.draw_see_through(pass, turn);
                self.text_displays.draw_see_through(pass, turn);
            }
        }
        if !self.packs_draw_front_lines(pass) {
            self.debug_lines.draw_front_lines(pass, depth_read);
        }
        if !self.packs_draw_front_texts(pass) {
            self.debug_lines.draw_front_texts(pass, depth_read);
        }
    }

    /// Stages of the improved transparency then composition (after the solids pass).
    /// Terrain in the terrain depth (boats' water mask included), elements in the
    /// main depth, clouds in theirs; bounds culling after the first stage.
    pub(super) fn draw_oit(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        use crate::oit::Stage;
        let Some(oit) = &self.oit else { return };
        let of_packs = self.pack_shaders.as_ref().map_or(0, |p| p.draws.len(Family::Entities, Layer::Last));
        let mask = of_packs > 0 || self.entities.as_ref().is_some_and(|e| e.has_water_mask());
        let ts = |name| self.stamp(name, Role::Inner);
        let water_mask = |enc: &mut wgpu::CommandEncoder| {
            let mut pass = oit.begin_water_mask(enc, ts("transparency: water mask"));
            pass.set_bind_group(0, &self.bind, &[]);
            self.pack_draws(Family::Entities, Layer::Last, &mut pass);
            if let Some(e) = &self.entities {
                e.draw_water_mask(&mut pass);
            }
        };
        if mask {
            water_mask(enc);
        }
        let terrain_depth = if mask { oit.terrain_depth() } else { &self.depth };
        let clouds = self.sky.has_clouds();
        for stage in Stage::ALL {
            let f = oit.frame(stage);
            let [terrain, features, cloud_pass] = stage.pass_names();
            {
                let mut pass = oit.begin(enc, stage, terrain_depth, true, terrain, ts(terrain));
                pass.set_bind_group(0, &self.bind, &[]);
                self.draw_translucent_terrain(&mut pass, stage, f);
            }
            {
                let mut pass = oit.begin(enc, stage, &self.depth, false, features, ts(features));
                pass.set_bind_group(0, &self.bind, &[]);
                self.draw_translucent_features(&mut pass, stage, f);
            }
            if stage == Stage::Bounds {
                oit.cull(enc, &self.depth, ts("transparency: bounds culling"));
            }
            if clouds {
                let mut pass = oit.begin_clouds(enc, stage, ts(cloud_pass));
                if !self.pack_draws(Family::Clouds, Layer::Stage(stage), &mut pass) {
                    self.sky.draw_clouds_oit(&mut pass, f);
                }
            }
            // Main depth changed by the culling: water mask redone on it.
            if stage == Stage::Bounds && mask {
                water_mask(enc);
            }
        }
        oit.composite(enc, view, &self.depth, ts("transparency: composition"));
    }

    /// Translucent elements (stage `f`): shadows, models, labels, texts, outlines, items,
    /// cracks, particles, debug, then border and weather; group 0 (camera) bound. Their order shows nothing.
    fn draw_translucent_features(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        stage: crate::oit::Stage,
        f: crate::oit::Frame<'_>,
    ) {
        let by_packs = |family, pass: &mut _| self.pack_draws(family, Layer::Stage(stage), pass);
        for family in [Family::Entities, Family::Items, Family::Lightning] {
            by_packs(family, pass);
        }
        if let Some(e) = &self.entities {
            e.draw_oit(pass, f);
            pass.set_bind_group(0, &self.bind, &[]);
        }
        let texts = by_packs(Family::WorldText, pass);
        if !texts {
            self.tags.draw_oit(pass, f);
            self.text_displays.draw_oit(pass, f);
        }
        let lines = by_packs(Family::Lines, pass);
        if !lines {
            self.outline.draw_oit(pass, f);
        }
        if !by_packs(Family::Beams, pass) {
            self.block_fx.draw_oit(pass, f);
        }
        if !by_packs(Family::Cracks, pass) {
            self.cracks.draw_oit(pass, f);
        }
        if !by_packs(Family::Particles, pass) {
            self.particles.draw_translucent_oit(pass, f);
        }
        let faces = by_packs(Family::Debug, pass);
        self.debug_lines.draw_oit(pass, f, GatheredByPacks { faces, lines, texts });
        pass.set_bind_group(0, &self.bind, &[]);
        if !by_packs(Family::WorldBorder, pass) {
            self.weather.draw_border_oit(pass, f);
        }
        if !by_packs(Family::Weather, pass) {
            self.weather.draw_oit(pass, f);
        }
    }
}

/// Pipelines of the translucent terrain in improved transparency: block faces (`vs`) and sorted
/// fluids (`vs_sorted`), back faces culled like the classic terrain.
fn terrain_oit_sets(
    device: &wgpu::Device,
    layouts: &crate::oit::Layouts,
    camera: &wgpu::BindGroupLayout,
    column: &wgpu::BindGroupLayout,
    vs_sorted: &str,
    opts: crate::terrain_shader::ShaderOpts,
) -> [crate::oit::Set; 2] {
    let module = layouts.module(
        device,
        "terrain (transparency)",
        &crate::terrain_shader::terrain(opts),
        include_str!("../terrain_oit.wgsl"),
    );
    let groups = [Some(camera), Some(column)];
    let face_vs = opts.face_entry();
    let faces = [Some(instance_layout(face_vs))];
    let sorted = [Some(instance_layout(vs_sorted))];
    let mut blocks = crate::oit::Spec::new(
        "translucent terrain (transparency)",
        &groups,
        &module,
        face_vs,
        &faces,
        "fs_translucent",
    )
    .cull(true);
    if face_vs == "vs" {
        blocks.topology = opts.topology();
    }
    [
        layouts.set(device, &blocks),
        layouts.set(
            device,
            &crate::oit::Spec::new(
                "sorted fluids (transparency)",
                &groups,
                &module,
                vs_sorted,
                &sorted,
                "fs_translucent",
            )
            .cull(true),
        ),
    ]
}
