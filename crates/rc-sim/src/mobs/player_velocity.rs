//! The velocity the server keeps for each player. A player's client decides where it stands, but
//! the server still ticks its body like any other (friction, gravity, collisions) and only puts
//! the position back afterwards. That velocity reaches the client when a hurt asks for it, at the end
//! of the tick of its world, before the player's own tick damps it; a player hit in the air keeps its
//! fall. The target of another player's blow gets it at once, raw;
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
    /// Where the body was at the end of the player's own tick, before it was put back.
    swing: Option<[f64; 3]>,
    /// It jumped, was pushed or knocked back: the others are told of it, velocity included, at the next
    /// tracking, whichever tick it falls on.
    needs_sync: bool,
    /// Its client sent a movement packet since the last tracking.
    moved: bool,
    /// Its simulated body bounced since the last tracking.
    bounced: bool,
    /// How far its packets, the pistons and the lids moved it since then: what its client did too.
    replayed: [f64; 3],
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
        (self.to_send, self.swing, self.needs_sync) = (false, None, false);
    }

    /// The others are to be told of its moves at the next tracking.
    pub(crate) fn request_sync(&mut self) {
        self.needs_sync = true;
    }

    pub(crate) fn needs_sync(&self) -> bool {
        self.needs_sync
    }

    /// Its client sent a movement packet, its own or its vehicle's.
    pub(crate) fn note_movement(&mut self) {
        self.moved = true;
    }

    pub(crate) fn moved(&self) -> bool {
        self.moved
    }

    pub(crate) fn bounced(&self) -> bool {
        self.bounced
    }

    /// The server moved it by `by` as its client did.
    pub(crate) fn replay(&mut self, by: [f64; 3]) {
        self.replayed = std::array::from_fn(|i| self.replayed[i] + by[i]);
    }

    pub(crate) fn replayed(&self) -> [f64; 3] {
        self.replayed
    }

    /// The tracking has gone by; `told`: it looked at the moves.
    pub(crate) fn tracked(&mut self, told: bool) {
        (self.moved, self.bounced, self.replayed) = (false, false, [0.0; 3]);
        self.needs_sync &= !told;
    }

    /// Teleported: what the tick's fall reached is of the place left, nobody is told of it.
    pub(crate) fn forget_swing(&mut self) {
        self.swing = None;
    }

    /// Where the last tick took the body, before the position its client gives was put back.
    pub(crate) fn swing(&self) -> Option<[f64; 3]> {
        self.swing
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

    /// A movement packet of the installed player was accepted: who sees it, whom it sees and its
    /// waypoints are looked at again.
    pub(crate) fn note_movement(&mut self) {
        self.waypoints.note_movement_packet(self.player_id);
        self.life.attrs.motion.note_movement();
    }

    /// One tick of the installed player's body on the server's side: its velocity, and whether it
    /// stands on the ground, which counts until its client says otherwise. A passenger's velocity
    /// is zero: its vehicle carries it. Returns the movement made, if any: its end, and what was
    /// wanted before the collisions.
    pub(crate) fn player_velocity_tick(&mut self) -> Option<([f64; 3], [f64; 3])> {
        if self.player_riding_any() {
            self.mobs.player_vel = [0.0; 3];
            self.life.attrs.motion.swing = None;
            return None;
        }
        let mut b = self.take_player_body();
        let moved = b.server_tick(self.sneaking, &self.world_for_room(self.room_for_player()), &self.phys);
        self.mobs.player_vel = b.vel;
        self.on_ground = b.on_ground;
        self.life.attrs.motion.bounced |= std::mem::take(&mut b.bounced);
        let to = b.pos;
        self.life.attrs.motion.swing = Some(to);
        self.life.attrs.motion.body = Some(b);
        self.player_body_walked(to);
        moved.map(|(_, to, wanted)| (to, wanted))
    }

    /// The installed player's movement packet left the ground upwards from `from`: a jump for the
    /// server too.
    pub(crate) fn player_jump_velocity(&mut self, from: [f64; 3]) {
        let mut b = self.take_player_body();
        b.pos = from;
        b.on_ground = true;
        let jumped = b.server_jump(&self.world_for_room(self.room_for_player().standing_at(from)), &self.phys);
        self.mobs.player_vel = b.vel;
        self.life.attrs.motion.body = Some(b);
        if jumped {
            self.life.attrs.motion.request_sync();
        }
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

    /// The velocity asked for by the hurts since the last tracking, sent to each player of the world the
    /// server works in (the host installed).
    pub(crate) fn send_requested_velocities(&mut self) {
        if self.client_world == self.dim.name {
            self.send_requested_velocity();
        }
        for i in 0..self.lan.as_ref().map_or(0, |l| l.guests.len()) {
            let asked = |s: &Server| {
                let ctx = s.lan.as_ref().and_then(|l| l.guests[i].ctx.as_ref());
                ctx.is_some_and(|c| c.attrs.motion.to_send && c.client_world == s.dim.name)
            };
            if asked(self) {
                self.as_guest(i, Server::send_requested_velocity);
            }
        }
    }

    /// The installed player's velocity, sent to it and to those who see it if a hurt asked for it.
    fn send_requested_velocity(&mut self) {
        if std::mem::take(&mut self.life.attrs.motion.to_send) {
            self.send_to_observers_of_current_player(self.told_velocity());
            self.send_player_velocity();
        }
    }

    /// End of a blow of another player on the installed one: the velocity its hurt asked for goes
    /// out at once, to it alone, and the server takes back the one from before the blow (`before`).
    pub(crate) fn send_velocity_of_blow(&mut self, before: [f64; 3]) {
        if std::mem::take(&mut self.life.attrs.motion.to_send) {
            self.send_player_velocity();
            self.mobs.player_vel = before;
        }
    }

    /// Pushes the installed player by `v`: added to its velocity, which the others are told at the
    /// next tracking.
    pub(crate) fn player_push(&mut self, v: [f64; 3]) {
        self.player_add_velocity(v);
        self.life.attrs.motion.request_sync();
    }

    /// Adds `v` to the installed player's velocity on the server's side. Its client hears of it
    /// only through a hurt's request or an explicit send; nothing tells the others ([`Self::player_push`]).
    pub(crate) fn player_add_velocity(&mut self, v: [f64; 3]) {
        let pv = self.mobs.player_vel;
        self.mobs.player_vel = [pv[0] + v[0], pv[1] + v[1], pv[2] + v[2]];
    }

    /// The installed player's velocity sent to its client now; a hurt's request, if any, stays.
    pub(crate) fn send_player_velocity(&self) {
        let _ = self.send_to_current(self.told_velocity());
    }

    fn told_velocity(&self) -> rc_client::Event {
        let velocity = super::track::lp_quantize(self.mobs.player_vel);
        rc_client::Event::Entity(rc_client::EntityEvent::Motion { id: self.player_id, velocity })
    }

    /// Impulse the server gives its player at once (enchantment): added, then sent, which answers
    /// a hurt's request as well.
    pub(crate) fn player_impulse(&mut self, v: [f64; 3]) {
        self.player_add_velocity(v);
        self.life.attrs.motion.to_send = false;
        self.send_player_velocity();
    }

    /// The installed player's swing or stab knocked its target back: it stops sprinting and keeps 0.6
    /// of its horizontal velocity, as its client does by itself.
    pub(crate) fn player_gave_knockback(&mut self) {
        let v = self.mobs.player_vel;
        self.mobs.player_vel = [v[0] * 0.6, v[1], v[2] * 0.6];
        if std::mem::take(&mut self.life.vit.sprinting) {
            self.send_attributes();
        }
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
        self.player_push([xa, 0.0, za]);
    }

    /// Entity push of the player against the mob `a`: moved apart from each other by
    /// 0.05 at most (the player on one side, the mob on the other).
    pub(crate) fn player_push_from(&mut self, a: &mut Mob) {
        let Some((xa, za)) = Self::entity_push_amount(self.pos, a.pos()) else { return };
        self.player_push([-xa, 0.0, -za]);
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
        self.life.attrs.motion.request_sync();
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
