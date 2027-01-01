//! Players pushed by a piston or by a lid that opens (shulker, shulker box). The client replays
//! the push and moves its own player; the server moves its copy too, without telling it: the
//! others and the mobs see the push at once, the blocks a piston push crosses react in the same
//! tick, and the next movement packet is checked from the pushed place (a client one tick late
//! that still says the old one is sent back when what pushed it now bars the way).

use rc_physics::Aabb;
use rc_physics::collide;
use rc_physics::piston::PistonTarget;

use crate::inside_blocks::Who;
use crate::server::Server;

/// The installed player.
struct PushedPlayer<'a>(&'a mut Server);

impl PistonTarget for PushedPlayer<'_> {
    fn bbox(&self) -> Aabb {
        self.0.player_aabb()
    }
    fn position(&self) -> [f64; 3] {
        self.0.pos
    }
    fn grounded(&self) -> bool {
        self.0.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.0.player_support() == Some(p)
    }
    // The speed of a player is its client's.
    fn launch(&mut self, _: usize, _: f64) {}
    fn piston_push(&mut self, d: [f64; 3]) {
        self.0.push_installed_player(d);
    }
}

impl Server {
    /// The players standing in this world whose box touches `area`, pushed or dragged by `apply`.
    pub(super) fn push_players(&mut self, area: &Aabb, apply: &dyn Fn(&mut dyn PistonTarget)) {
        self.each_player_touching(area, &|s| apply(&mut PushedPlayer(s)));
    }

    /// The same players moved by `d`, by an opening lid: an ordinary movement with its collisions,
    /// no cap, the blocks crossed felt with the other movements of the tick.
    pub(crate) fn shove_players(&mut self, area: &Aabb, d: [f64; 3]) {
        self.each_player_touching(area, &|s| {
            let from = s.pos;
            s.move_installed_player(d);
            s.inside_record_player(from);
        });
    }

    /// `f` with each player standing in this world whose box touches `area` installed: not the
    /// spectators, nor those riding or seated, whom their vehicle or cushion takes along.
    fn each_player_touching(&mut self, area: &Aabb, f: &dyn Fn(&mut Server)) {
        let unless_seated = |s: &mut Server| {
            if s.player_vehicle_id().is_none() && s.deco.seat.is_none() {
                f(s);
            }
        };
        if self.player_stands_here()
            && self.game_mode != 3
            && !self.life.vit.dead
            && self.player_aabb().intersects(area)
        {
            unless_seated(self);
        }
        for other in self.lan_peers() {
            if other.game_mode != 3 && other.bbox.intersects(area) {
                self.as_player(other.who, unless_seated);
            }
        }
    }

    /// The movement `d` with its collisions; the next movement packet is checked from its end.
    fn move_installed_player(&mut self, d: [f64; 3]) {
        let room = self.room_for_player();
        let step = self.player_attribute("minecraft:step_height");
        let room = self.world_for_room(room);
        let world = self.met_by_player(&room, self.pos);
        let moved = collide::resolve(&world, &self.player_aabb(), d, self.on_ground, step);
        self.pos = std::array::from_fn(|k| self.pos[k] + moved[k]);
        self.last_good = self.pos;
        self.life.attrs.motion.replay(moved);
    }

    /// The push of a piston: at most 0.51 block per axis and per tick, its collisions, then the effects
    /// of the blocks between both places, even when the cap leaves nothing.
    fn push_installed_player(&mut self, d: [f64; 3]) {
        let d = self.life.vit.piston_deltas.limit(self.time, d);
        let from = self.pos;
        if d != [0.0; 3] {
            self.move_installed_player(d);
        }
        // The push alone, then forgotten: the pass of the player's tick keeps its own movements and
        // starts from the pushed place.
        let own_moves = std::mem::take(&mut self.life.inside);
        self.life.inside_old = Some(from);
        if self.pos != from {
            self.life.inside.record(from, self.pos, d);
        }
        self.inside_blocks(&mut Who::Player);
        self.life.inside = own_moves;
    }
}
