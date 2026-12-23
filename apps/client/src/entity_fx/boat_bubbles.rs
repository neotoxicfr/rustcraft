//! Boats over a bubble column: a splash now and then, drawn and heard by this client alone (the
//! server only counts the column's delayed effect).

use rc_physics::Fluid;

use crate::entities::Entity;
use crate::particles::{Kind as PKind, Options as POptions, TickWorld};

/// Chances of a splash (one in a hundred each) that boat `e` gets this tick: two per bubble column
/// block it touches with nothing solid or liquid above (`open_column`), none with its eyes under
/// water (`water`: height of the water in a cell, 0 without any).
fn chances(
    e: &Entity,
    dims: &[[f32; 4]],
    open_column: impl Fn([i32; 3]) -> bool,
    water: impl Fn([i32; 3]) -> f32,
) -> usize {
    let size = e.size(dims);
    let eye = [e.pos[0], e.pos[1] + f64::from(size.eye), e.pos[2]];
    let cell = eye.map(|v| v.floor() as i32);
    if f64::from(cell[1]) + f64::from(water(cell)) > eye[1] {
        return 0;
    }
    let (r, h, inset) = (f64::from(size.w) / 2.0, f64::from(size.h), f64::from(1.0e-5f32));
    let lo = [e.pos[0] - r + inset, e.pos[1] + inset, e.pos[2] - r + inset].map(|v| v.floor() as i32);
    let hi = [e.pos[0] + r - inset, e.pos[1] + h - inset, e.pos[2] + r - inset].map(|v| v.floor() as i32);
    let mut open = 0;
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                open += usize::from(open_column([x, y, z]));
            }
        }
    }
    2 * open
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
            let fluid = |[x, y, z]: [i32; 3]| w.fluid(x, y, z);
            let open_column = |[x, y, z]: [i32; 3]| {
                w.phys.is_bubble_column(w.state(x, y, z).unwrap_or(0))
                    && w.phys.shape(w.state(x, y + 1, z).unwrap_or(0)).is_empty()
                    && fluid([x, y + 1, z]).0 == Fluid::None
            };
            let water = |c: [i32; 3]| Some(fluid(c)).filter(|f| f.0 == Fluid::Water).map_or(0.0, |f| f.1);
            let pos = e.pos;
            for _ in 0..chances(e, &self.entities.dims, open_column, water) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::Entities;
    use rc_client::EntityEvent;
    use rc_proto_v777::entity::AddEntity;

    /// A floating boat over columns open to the air splashes, twice as often per block since the
    /// game's pass runs twice; away from them or sunk, never. Before: silent and dry.
    #[test]
    fn a_floating_boat_splashes_over_open_bubble_columns() {
        let dims = vec![[1.375, 0.5625, 0.478_125, 0.0]];
        let mut ents = Entities { type_names: vec!["minecraft:oak_boat".into()], dims, ..Default::default() };
        let pos = [0.5, 63.5, 0.5];
        let add = AddEntity { id: 1, uuid: 1, kind: 0, pos, velocity: [0.0; 3], pitch: 0.0, yaw: 0.0, head_yaw: 0.0, data: 0 };
        ents.apply(EntityEvent::Add(Box::new(add)));
        let (boat, water) = (&ents.map[&1], |[_, y, _]: [i32; 3]| if y <= 63 { 0.875 } else { 0.0 });
        let two = |c: [i32; 3]| c == [0, 63, 0] || c == [1, 63, 1];
        assert_eq!(chances(boat, &ents.dims, two, water), 4);
        assert_eq!(chances(boat, &ents.dims, |c| c == [3, 63, 0], water), 0, "column beside the boat");
        assert_eq!(chances(boat, &ents.dims, two, |_| 1.0), 0, "eyes under water");
    }
}
