//! Lift of an erupting geyser on what this client moves itself: the local player, the vehicle they
//! pilot, and the bodies simulated on both sides (items, orbs, falling blocks, TNT, projectiles).
//! The server never sends the player a velocity for it.

use rc_physics::Aabb;

use crate::entities::Entities;
use crate::{App, entity_motion, projectile_sim};

/// Column of an erupting geyser for one tick, and the upward speed under which it pushes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeyserLaunch {
    pub area: Aabb,
    pub max_speed: f64,
}

impl GeyserLaunch {
    /// Column above the sulfur at `sulfur`: its first block stretched up to `height` blocks (down
    /// by one when nothing is free, as in the game), over `water` blocks of water.
    pub fn new(sulfur: [i32; 3], water: i32, height: i32) -> Self {
        let base = Aabb::UNIT.offset(f64::from(sulfur[0]), f64::from(sulfur[1] + 1), f64::from(sulfur[2]));
        GeyserLaunch {
            area: base.expand_towards([0.0, f64::from(height - 1), 0.0]),
            max_speed: f64::from(0.3f32) + f64::from(water) * 0.1,
        }
    }

    fn lift(&self, vel: &mut [f64; 3]) {
        if vel[1] < self.max_speed {
            vel[1] += f64::from(0.2f32);
        }
    }
}

/// A fall that has almost stopped counts one block at most.
fn cap_fall(vel: &[f64; 3], fall: &mut f64) {
    if vel[1] > -0.5 && *fall > 1.0 {
        *fall = 1.0;
    }
}

/// The columns, one after the other, on the local player (`free`: on no vehicle). Flying, only their fall is
/// capped.
pub(crate) fn launch_player(columns: &[GeyserLaunch], p: &mut rc_physics::Player, free: bool) {
    let body = p.bounding_box();
    for c in columns.iter().filter(|c| c.area.intersects(&body)) {
        cap_fall(&p.vel, &mut p.fall_distance);
        if free && !p.flying {
            c.lift(&mut p.vel);
        }
    }
}

/// The columns on the vehicle the local player pilots.
pub(crate) fn launch_vehicle(columns: &[GeyserLaunch], m: &mut rc_physics::mounts::Mount) {
    let body = m.bounding_box();
    for c in columns.iter().filter(|c| c.area.intersects(&body)) {
        cap_fall(&m.vel, &mut m.fall_distance);
        c.lift(&mut m.vel);
    }
}

/// The columns on the bodies simulated here between two server resyncs.
pub(crate) fn launch_bodies(columns: &[GeyserLaunch], ents: &mut Entities) {
    if columns.is_empty() {
        return;
    }
    for e in ents.map.values_mut() {
        if e.vehicle.is_some() || !(entity_motion::simulated(&e.kind) || projectile_sim::simulated(e)) {
            continue;
        }
        let s = e.base_size(&ents.dims);
        let (r, h) = (f64::from(s.w) / 2.0, f64::from(s.h));
        let p = e.pos;
        let body = Aabb { min: [p[0] - r, p[1], p[2] - r], max: [p[0] + r, p[1] + h, p[2] + r] };
        for c in columns.iter().filter(|c| c.area.intersects(&body)) {
            c.lift(&mut e.velocity);
        }
    }
}

impl App {
    /// Columns asked by the last tick of the block entities, applied before the movements of the
    /// next tick.
    pub(crate) fn launch_by_geysers(&mut self) {
        let columns = std::mem::take(&mut self.block_entities.launches);
        if columns.is_empty() {
            return;
        }
        if self.positioned && !self.hud.dead() && self.env.game_mode != 3 {
            let free = self.player_vehicle().is_none();
            launch_player(&columns, &mut self.player, free);
        }
        self.riding.launch_vehicle(&columns);
        launch_bodies(&columns, &mut self.entities);
        // Kept for its room.
        self.block_entities.launches = columns;
        self.block_entities.launches.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Y: f64 = 64.0;

    /// One block of water above a sulfur at y 63: six free blocks from y 64.
    fn column() -> GeyserLaunch {
        GeyserLaunch::new([0, 63, 0], 1, 6)
    }

    fn player(y: f64, vy: f64) -> rc_physics::Player {
        let mut p = rc_physics::Player::new([0.5, y, 0.5], 0.0, 0.0);
        p.vel = [0.0, vy, 0.0];
        p.fall_distance = 5.0;
        p
    }

    #[test]
    fn column_stretches_from_the_block_on_the_sulfur() {
        let c = column();
        assert_eq!((c.area.min, c.area.max), ([0.0, 64.0, 0.0], [1.0, 70.0, 1.0]));
        assert_eq!(c.max_speed, f64::from(0.3f32) + 0.1);
        // Nothing free: the block and the one under it.
        let blocked = GeyserLaunch::new([0, 63, 0], 1, 0);
        assert_eq!((blocked.area.min[1], blocked.area.max[1]), (63.0, 65.0));
    }

    /// Lifted by 0.2 a tick below the speed of the column, which grows with the water. Two pushes stop
    /// just short of the 0.4 of one block of water (single-precision 0.2 and 0.3): a third one is
    /// given, like in the game. The fall is capped at one block once it is slow enough.
    #[test]
    fn player_is_lifted_up_to_the_speed_of_the_column() {
        let mut p = player(Y, 0.0);
        let mut speeds = Vec::new();
        for _ in 0..4 {
            launch_player(&[column()], &mut p, true);
            speeds.push(p.vel[1]);
        }
        let step = f64::from(0.2f32);
        assert_eq!(speeds, [step, step + step, step + step + step, step + step + step]);
        assert_eq!(p.fall_distance, 1.0);

        let mut fast = player(Y, -0.8);
        launch_player(&[column()], &mut fast, true);
        assert_eq!((fast.vel[1], fast.fall_distance), (-0.8 + step, 5.0), "still falling fast");
        // Two columns over the same place push one after the other.
        launch_player(&[column(), column()], &mut fast, true);
        assert!((fast.vel[1] - (-0.8 + 3.0 * step)).abs() < 1e-12);
    }

    /// Flying or carried by a vehicle: the fall is capped, the speed untouched. Outside: nothing.
    #[test]
    fn flying_or_riding_player_keeps_its_speed() {
        let mut flying = player(Y, 0.0);
        flying.flying = true;
        launch_player(&[column()], &mut flying, true);
        assert_eq!((flying.vel[1], flying.fall_distance), (0.0, 1.0));
        let mut rider = player(Y, 0.0);
        launch_player(&[column()], &mut rider, false);
        assert_eq!((rider.vel[1], rider.fall_distance), (0.0, 1.0));
        let mut above = player(Y + 6.0, 0.0);
        launch_player(&[column()], &mut above, true);
        assert_eq!((above.vel[1], above.fall_distance), (0.0, 5.0));
    }

    /// The vehicle the local player pilots is lifted here, its fall capped; beside the column, nothing.
    #[test]
    fn piloted_vehicle_is_lifted() {
        use rc_physics::mounts::{Kind, Mount};
        let lifted = |x: f64| {
            let mut boat = Mount::new(Kind::Boat, [x, Y + 1.0, 0.5], 0.0, 0.0, 1.375, 0.5625);
            boat.fall_distance = 5.0;
            launch_vehicle(&[column()], &mut boat);
            (boat.vel, boat.fall_distance)
        };
        assert_eq!(lifted(0.5), ([0.0, f64::from(0.2f32), 0.0], 1.0));
        assert_eq!(lifted(3.5), ([0.0; 3], 5.0));
    }

    /// A dropped item rises with the geyser between two server resyncs; a mob, an eye of ender, an
    /// item carried by a vehicle or one beside the column does not change speed on this client.
    #[test]
    fn bodies_simulated_here_are_lifted() {
        use rc_client::EntityEvent;
        use rc_proto_v777::entity::AddEntity;
        let names = ["minecraft:item", "minecraft:arrow", "minecraft:pig", "minecraft:eye_of_ender"];
        let mut ents = Entities {
            type_names: names.iter().map(|&n| n.into()).collect(),
            dims: vec![
                [0.25, 0.25, 0.2125, 0.25],
                [0.5, 0.5, 0.13, 0.5],
                [0.9, 0.9, 0.765, 0.9],
                [0.25, 0.25, 0.2125, 0.25],
            ],
            ..Default::default()
        };
        for (id, kind, x) in [(1, 0, 0.5), (2, 1, 0.5), (3, 2, 0.5), (4, 0, 3.5), (5, 0, 0.5), (6, 3, 0.5)] {
            let pos = [x, Y + 1.0, 0.5];
            let add = AddEntity {
                id,
                uuid: id as u128,
                kind,
                pos,
                velocity: [0.0; 3],
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                data: 0,
            };
            ents.apply(EntityEvent::Add(Box::new(add)));
        }
        ents.map.get_mut(&5).expect("item").vehicle = Some(3);
        launch_bodies(&[column()], &mut ents);
        let up = |id: i32| ents.map[&id].velocity[1];
        let step = f64::from(0.2f32);
        assert_eq!([up(1), up(2), up(3), up(4), up(5), up(6)], [step, step, 0.0, 0.0, 0.0, 0.0]);
    }
}
