//! Boats over a bubble column: a splash now and then, drawn and heard by this client alone (the
//! server only counts the column's delayed effect).

use crate::entities::Entity;
use crate::particles::{Kind as PKind, Options as POptions, TickWorld};

/// Chances of a splash (one in a hundred each) that boat `e` gets this tick: two per bubble column
/// block it touches with nothing solid or liquid above, none with its eyes under water.
fn chances(w: &TickWorld<'_>, e: &Entity, dims: &[[f32; 4]]) -> usize {
    let size = e.size(dims);
    let (r, h, inset) = (f64::from(size.w) / 2.0, f64::from(size.h), f64::from(1.0e-5f32));
    let lo = [e.pos[0] - r + inset, e.pos[1] + inset, e.pos[2] - r + inset].map(|v| v.floor() as i32);
    let hi = [e.pos[0] + r - inset, e.pos[1] + h - inset, e.pos[2] + r - inset].map(|v| v.floor() as i32);
    let mut open = 0;
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                if !w.phys.is_bubble_column(w.state(x, y, z).unwrap_or(0)) {
                    continue;
                }
                let above = w.state(x, y + 1, z).unwrap_or(0);
                let free = w.phys.shape(above).is_empty() && w.fluid(x, y + 1, z).0 == rc_physics::Fluid::None;
                open += usize::from(free);
            }
        }
    }
    let eye = [e.pos[0], e.pos[1] + f64::from(size.eye), e.pos[2]];
    let cell = eye.map(|v| v.floor() as i32);
    let (fluid, height) = w.fluid(cell[0], cell[1], cell[2]);
    let under_water = fluid == rc_physics::Fluid::Water && f64::from(cell[1]) + f64::from(height) > eye[1];
    if under_water { 0 } else { 2 * open }
}

impl crate::App {
    /// Splashes of the boats `ids` this tick.
    pub(super) fn boat_bubble_splashes(&mut self, ids: &[i32]) {
        for id in ids {
            let Some(e) = self.entities.map.get(id) else { continue };
            let w = TickWorld {
                grid: &self.world.grid,
                min_y: self.world.min_y,
                height: self.world.height,
                phys: &self.phys,
                player: None,
                scope: None,
            };
            let pos = e.pos;
            for _ in 0..chances(&w, e, &self.entities.dims) {
                let r = &mut self.world_random;
                if r.f() >= 0.01 {
                    continue;
                }
                if let Some(a) = self.audio.get() {
                    let (name, pitch) = ("minecraft:entity.generic.splash", 0.8 + 0.4 * r.f());
                    a.play(name, rc_audio::Category::Neutral, Some(pos), 1.0, pitch, None);
                }
                let at = [pos[0] + f64::from(r.f()), pos[1] + 0.7, pos[2] + f64::from(r.f())];
                self.particles.spawn(PKind::Splash, &POptions::default(), at, [0.0; 3]);
            }
        }
    }
}
