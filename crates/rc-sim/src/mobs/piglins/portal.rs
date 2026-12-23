//! Nether portal that spawns zombified piglins (random block tick): outside peaceful, monster
//! spawning allowed, environment attribute `gameplay/nether_portal_spawns_piglin` true
//! (Overworld), draw `2000 < difficulty`, player close enough; goes down the portal column to
//! the frame and spawns the mob above the first non-portal block if it accepts the spawn.

use super::super::spawn::{Group, Reason};
use super::super::species::Kind;
use crate::dims::EntPortal;
use crate::portal::ENTITY_COOLDOWN;
use crate::server::Server;

const KEY: &str = "minecraft:gameplay/nether_portal_spawns_piglin";

/// Chunks (Chebyshev) around a player holding tickets that count as close whoever it is.
const CLOSE_CHUNKS: i32 = 5;

impl Server {
    /// Random tick of a Nether portal block; false if the state is not one.
    pub(crate) fn pig_portal_random_tick(&mut self, state: u32, p: [i32; 3]) -> bool {
        if self.state_name(state) != "minecraft:nether_portal" {
            return false;
        }
        let diff = self.level.difficulty_id();
        let monsters = self.rule("minecraft:spawn_mobs", true) && self.rule("minecraft:spawn_monsters", true);
        if monsters
            && diff != 0
            && super::env_bool(self, p, KEY, false)
            && self.bs.rng.next_int_bound(2000) < diff
            && self.player_close_for_spawning(p)
        {
            let mut q = p;
            while self.state_name(self.st(q)) == "minecraft:nether_portal" {
                q[1] -= 1;
            }
            if self.valid_spawn_on(q, Kind::ZombifiedPiglin) {
                self.pig_spawn_structure(Kind::ZombifiedPiglin, [q[0], q[1] + 1, q[2]]);
            }
        }
        true
    }

    /// A player of this world (the host when it stands here, the guests who entered it; not one
    /// removed after its death) is close enough to the chunk of `p`: within 5 chunks of it for any
    /// player holding tickets, a spectator too under the rule `spectators_generate_chunks`;
    /// farther, a non-spectator within 128 blocks (horizontal) of the chunk center.
    pub(crate) fn player_close_for_spawning(&self, p: [i32; 3]) -> bool {
        let chunk = (p[0] >> 4, p[2] >> 4);
        let holder_close = |c: &(i32, i32)| (c.0 - chunk.0).abs().max((c.1 - chunk.1).abs()) <= CLOSE_CHUNKS;
        if self.sim_centers().iter().any(holder_close) {
            return true;
        }
        let center = [f64::from(p[0].div_euclid(16) * 16 + 8), f64::from(p[2].div_euclid(16) * 16 + 8)];
        let close = |game_mode: i32, vit: &crate::vitals::Vitals, pos: [f64; 3]| {
            let (dx, dz) = (center[0] - pos[0], center[1] - pos[2]);
            game_mode != 3 && !vit.removed_after_death() && dx * dx + dz * dz < 128.0 * 128.0
        };
        (self.player_stands_here() && close(self.game_mode, &self.life.vit, self.pos))
            || self.joined_guests_here().any(|(_, c)| close(c.game_mode, &c.vit, c.pos))
    }

    /// "Structure" spawn of a type at a block position, without ground search: block center,
    /// drawn orientation (world random), finalization, portal return delay, addition, ambient sound.
    pub(crate) fn pig_spawn_structure(&mut self, kind: Kind, p: [i32; 3]) {
        let yaw = super::super::mth::wrap(self.mobs.rng.next_float() * 360.0);
        let pos = [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5];
        let mut m = self.new_mob(kind, pos, yaw);
        m.head_yaw = m.yaw;
        m.body_yaw = m.yaw;
        let mut g = Group::default();
        self.finalize_spawn(&mut m, Reason::Structure, &mut g);
        // Born in the portal: like something that has just come out of it, it stays on this side as
        // long as it stands there, and so does the chicken a baby rides.
        for id in std::iter::once(m.id).chain(m.mount.vehicle) {
            self.dims.ents.insert(id, EntPortal { cooldown: ENTITY_COOLDOWN, proc: None });
        }
        if let Some(a) = kind.info().ambient {
            let a = a.to_owned();
            self.make_sound(&mut m, &a);
        }
        self.add_mob(m);
    }
}
