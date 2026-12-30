//! The velocity the server keeps for each player. A player's client decides where it stands, but
//! the server still ticks its body like any other (friction, gravity, collisions) and only puts
//! the position back afterwards. That velocity reaches the client when a hurt asks for it, at the
//! entity tracking of the next tick: a knockback has then gone through one simulated tick, and a
//! player hit in the air keeps its fall. The target of another player's blow gets it at once, raw;
//! the players its sweep reaches get theirs like any hurt.

use rc_physics::{Player, Pose};

use super::body::PlayerPose;
use super::mob::Mob;
use crate::server::Server;

/// What the server keeps of a player's movement besides its velocity (`Mobs::player_vel`).
#[derive(Default)]
pub(crate) struct PlayerMotion {
    /// The body ticked on the server's side, made at the first need. It takes its position, look,
    /// pose and state from the player at every tick, and its attributes as they are sent; its own
    /// are the slowdown of a cobweb and the like.
    body: Option<Box<Player>>,
    /// The velocity goes to the client at the next tracking.
    to_send: bool,
}

impl PlayerMotion {
    fn body(&mut self) -> &mut Player {
        self.body.get_or_insert_with(|| Box::new(Player::new([0.0; 3], 0.0, 0.0)))
    }

    /// An attribute changed: base and modifiers, as the client is told them.
    pub(crate) fn attribute(&mut self, name: &str, base: f64, mods: &[(String, f64, i32)]) {
        self.body().set_attribute(name, base, mods.to_vec());
    }

    /// A new player entity: nothing asks for its velocity yet.
    pub(crate) fn forget_request(&mut self) {
        self.to_send = false;
    }
}

impl Server {
    /// The body of the installed player set where the player is and as it is; to be put back.
    fn take_player_body(&mut self) -> Box<Player> {
        self.life.attrs.motion.body();
        let mut b = self.life.attrs.motion.body.take().expect("just made");
        b.pos = self.pos;
        b.vel = self.mobs.player_vel;
        b.on_ground = self.on_ground;
        b.fall_distance = self.life.vit.fall;
        (b.yaw, b.pitch) = (self.yaw, self.pitch);
        b.flying = self.flying;
        b.spectator = self.game_mode == 3;
        b.sprinting = self.life.vit.sprinting;
        b.swimming = self.mobs.sea.player_swimming;
        b.pose = match self.player_pose() {
            PlayerPose::Standing => Pose::Standing,
            PlayerPose::Crouching => Pose::Crouching,
            PlayerPose::FallFlying => Pose::FallFlying,
            PlayerPose::SpinAttack => Pose::SpinAttack,
            PlayerPose::Swimming | PlayerPose::Asleep => Pose::Swimming,
        };
        for id in [
            "minecraft:jump_boost",
            "minecraft:levitation",
            "minecraft:slow_falling",
            "minecraft:dolphins_grace",
            "minecraft:weaving",
        ] {
            b.effects.set(id, self.life.fx.amp(id));
        }
        b.fast_lava = self.fast_lava();
        b.fall_flying = self.proj_player.fall_flying;
        b.leather_boots = self.wears_leather_boots();
        b
    }

    /// Leather boots on the feet of the installed player: it walks on powder snow.
    pub(crate) fn wears_leather_boots(&self) -> bool {
        self.slots[8].as_ref().is_some_and(|s| s.id == "minecraft:leather_boots")
    }

    /// One tick of the installed player's body on the server's side: its velocity, and whether it
    /// stands on the ground, which counts until its client says otherwise. A passenger's velocity
    /// is zero: its vehicle carries it. Returns the movement made, if any: its end, and what was
    /// wanted before the collisions.
    pub(crate) fn player_velocity_tick(&mut self) -> Option<([f64; 3], [f64; 3])> {
        if self.player_riding_any() {
            self.mobs.player_vel = [0.0; 3];
            return None;
        }
        let mut b = self.take_player_body();
        let moved = b.server_tick(self.sneaking, &self.world_for_room(self.room_for_player()), &self.phys);
        self.mobs.player_vel = b.vel;
        self.on_ground = b.on_ground;
        self.life.attrs.motion.body = Some(b);
        moved.map(|(_, to, wanted)| (to, wanted))
    }

    /// The installed player's movement packet left the ground upwards from `from`: a jump for the
    /// server too.
    pub(crate) fn player_jump_velocity(&mut self, from: [f64; 3]) {
        let mut b = self.take_player_body();
        b.pos = from;
        b.on_ground = true;
        b.server_jump(&self.world_for_room(self.room_for_player().standing_at(from)), &self.phys);
        self.mobs.player_vel = b.vel;
        self.life.attrs.motion.body = Some(b);
    }

    /// The movement `d` told by the installed player's client, as its body on the server's side
    /// makes it: slowed down, its velocity lost, when a cobweb or the like holds it.
    pub(crate) fn player_told_movement(&mut self, d: [f64; 3]) -> [f64; 3] {
        let body = self.life.attrs.motion.body();
        body.vel = self.mobs.player_vel;
        let made = body.server_told_movement(d);
        self.mobs.player_vel = body.vel;
        made
    }

    /// The movement told by the client, wanted as `d` and made as `m`, ends at `reached`: the block
    /// there slows the velocity the server holds.
    pub(crate) fn player_told_movement_ends(&mut self, reached: [f64; 3], d: [f64; 3], m: [f64; 3]) {
        let mut b = self.take_player_body();
        b.pos = reached;
        let world = self.world_for_room(self.room_for_player().standing_at(reached));
        b.server_told_end(d, m, &world, &self.phys);
        self.mobs.player_vel = b.vel;
        self.life.attrs.motion.body = Some(b);
    }

    /// The installed player's velocity goes to its client at the next tracking.
    pub(crate) fn request_player_velocity(&mut self) {
        self.life.attrs.motion.to_send = true;
    }

    /// The velocity asked for by the hurts since the last tracking, sent to each player.
    pub(crate) fn send_requested_velocities(&mut self) {
        self.send_requested_velocity();
        for i in 0..self.lan.as_ref().map_or(0, |l| l.guests.len()) {
            let asked = |s: &Server| {
                let ctx = s.lan.as_ref().and_then(|l| l.guests[i].ctx.as_ref());
                ctx.is_some_and(|c| c.attrs.motion.to_send)
            };
            if asked(self) {
                self.as_guest(i, |sv| {
                    sv.send_requested_velocity();
                });
            }
        }
    }

    /// The installed player's velocity sent if a hurt asked for it.
    fn send_requested_velocity(&mut self) -> bool {
        let asked = std::mem::take(&mut self.life.attrs.motion.to_send);
        if asked {
            self.send_player_velocity();
        }
        asked
    }

    /// End of a blow of another player on the installed one: the velocity its hurt asked for goes
    /// out at once, raw, and the server takes back the one from before the blow (`before`).
    pub(crate) fn send_velocity_of_blow(&mut self, before: [f64; 3]) {
        if self.send_requested_velocity() {
            self.mobs.player_vel = before;
        }
    }

    /// Adds `v` to the installed player's velocity on the server's side. Its client hears of it
    /// only through a hurt's request or an explicit send.
    pub(crate) fn player_add_velocity(&mut self, v: [f64; 3]) {
        let pv = self.mobs.player_vel;
        self.mobs.player_vel = [pv[0] + v[0], pv[1] + v[1], pv[2] + v[2]];
    }

    /// The installed player's velocity sent to its client now; a hurt's request, if any, stays.
    pub(crate) fn send_player_velocity(&self) {
        let velocity = super::track::lp_quantize(self.mobs.player_vel);
        let _ = self.send(rc_client::Event::Entity(rc_client::EntityEvent::Motion { id: self.player_id, velocity }));
    }

    /// Impulse the server gives its player at once (enchantment): added, then sent, which answers
    /// a hurt's request as well.
    pub(crate) fn player_impulse(&mut self, v: [f64; 3]) {
        self.player_add_velocity(v);
        self.request_player_velocity();
        self.send_requested_velocity();
    }

    /// The installed player's swing or stab knocked its target back: it stops sprinting and keeps 0.6
    /// of its horizontal velocity, as its client does by itself.
    pub(crate) fn player_gave_knockback(&mut self) {
        let v = self.mobs.player_vel;
        self.mobs.player_vel = [v[0] * 0.6, v[1], v[2] * 0.6];
        self.life.vit.sprinting = false;
    }

    /// Share (`xa`, `za`) of the push between the installed player and a living entity it touches,
    /// away from it: nothing for a dead, sleeping, riding, climbing or spectating player.
    pub(crate) fn player_pushed_apart(&mut self, xa: f64, za: f64) {
        if self.game_mode == 3
            || self.life.vit.dead
            || self.life.vit.sleeping.is_some()
            || self.player_riding_any()
            || self.player_on_climbable()
        {
            return;
        }
        self.player_add_velocity([xa, 0.0, za]);
    }

    /// Entity push of the player against the mob `a`: moved apart from each other by
    /// 0.05 at most (the player on one side, the mob on the other).
    pub(crate) fn player_push_from(&mut self, a: &mut Mob) {
        let Some((xa, za)) = Self::entity_push_amount(self.pos, a.pos()) else { return };
        self.player_add_velocity([-xa, 0.0, -za]);
        a.vel = [a.vel[0] + xa, a.vel[1], a.vel[2] + za];
        a.needs_sync = true;
    }

    /// Knockback of the installed player: half its velocity kept, the push added; upwards from the
    /// ground only, a fall goes on. Nothing when the knockback resistance cancels it.
    pub(crate) fn player_knockback(&mut self, power: f64, mut xd: f64, mut zd: f64) {
        // W8a: knockback resistance (netherite, `/attribute`) like a mob's knockback.
        let power = power * (1.0 - self.player_attribute("minecraft:knockback_resistance"));
        if power <= 0.0 {
            return;
        }
        while xd * xd + zd * zd < f64::from(1.0e-5f32) {
            xd = (self.mobs.rng.next_double() - self.mobs.rng.next_double()) * 0.01;
            zd = (self.mobs.rng.next_double() - self.mobs.rng.next_double()) * 0.01;
        }
        let l = (xd * xd + zd * zd).sqrt();
        let v = self.mobs.player_vel;
        self.mobs.player_vel = [
            v[0] / 2.0 - xd / l * power,
            if self.on_ground { (v[1] / 2.0 + power).min(0.4) } else { v[1] },
            v[2] / 2.0 - zd / l * power,
        ];
    }
}

#[cfg(test)]
#[path = "player_velocity_tests.rs"]
mod player_velocity_tests;
