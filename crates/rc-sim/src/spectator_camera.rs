//! A spectator's camera set on an entity (`spectator_action` click, `/spectate`). Like the game,
//! the player rides along with the watched entity: each of their ticks puts them on its position
//! and rotation, so the chunks around it load (the tracked area follows the player). The camera
//! comes back to the player's own eyes when the entity is gone or dead, when the player sneaks,
//! when they leave the spectator mode, and before a teleport by `/tp`, `/spreadplayers`, the
//! spectator menu or a portal clicked as a spectator.

use rc_client::Event;

use crate::commands::ents::E;
use crate::server::Server;

/// What the camera needs of an entity no command finds.
struct SimulatedBody {
    pos: [f64; 3],
    /// Yaw, pitch.
    rot: [f32; 2],
    /// A click can aim at it.
    pickable: bool,
}

impl Server {
    /// Entity whose eyes the installed player looks through, `None` for their own.
    pub(crate) fn spectated_entity(&self) -> Option<E> {
        self.prog.cmds.camera.filter(|&e| e != E::Player)
    }

    /// Moves the installed player's camera to `target` (`None` or the player: their own eyes).
    /// A change puts the player where the new camera stands (their own rotation kept, a teleport
    /// the client answers) and tells the client which entity it looks through; asking for the
    /// camera already in place sends nothing, like the game.
    pub(crate) fn set_camera(&mut self, target: Option<E>) {
        let target = target.filter(|&e| e != E::Player);
        if target == self.spectated_entity() {
            return;
        }
        self.prog.cmds.camera = target;
        let stand_at = target.map_or(self.pos, |e| self.camera_place(e).0);
        self.teleport_to(stand_at);
        // The client ignores a camera packet naming an entity it does not know, and nothing sends
        // it again: like the game, which runs the moved player's tracking before that packet, a
        // target the move brings within range is paired first (one still out of range or in a
        // chunk the client lacks stays unknown, and the packet is ignored there too).
        if let Some(e) = target {
            self.pair_camera_target(e);
        }
        let looked_through = target.map_or(self.player_id, |e| self.ent_id(e));
        let _ = self.send(Event::SetCamera(looked_through));
    }

    /// Pairs the camera's new target with the installed player if they now see it (a mob, a vehicle
    /// or an end crystal). Items and orbs are announced everywhere, kept compounds with their chunk;
    /// another player keeps the end-of-tick pass.
    fn pair_camera_target(&mut self, e: E) {
        match e {
            E::Mob(id) => {
                let Some(i) = self.mob_index(id) else { return };
                let Some(mut m) = self.mobs.list.take(i) else { return };
                self.pair_mob_with_installed_player(&mut m);
                self.mobs.list.put(i, m);
            }
            E::Other(id) => {
                let Some((i, mut c)) = self.cart_take(id) else {
                    self.pair_crystal_with_installed_player(id);
                    return;
                };
                if !c.track.seen && self.cart_visible(&c) {
                    self.cart_pair(&mut c);
                }
                self.cart_put(i, c);
            }
            _ => {}
        }
    }

    /// The camera of player `e` (the installed one or a LAN guest) back to their own eyes.
    pub(crate) fn reset_camera_of(&mut self, e: E) {
        match e {
            E::Player => self.set_camera(None),
            E::OtherPlayer(_) => {
                let _ = self.on_player(e, |sv| sv.set_camera(None));
            }
            _ => {}
        }
    }

    /// The camera's part of the player's own tick: back to their eyes once the watched entity is
    /// gone or dead; otherwise the player stands on its position and rotation, and holding the
    /// sneak key brings the camera back.
    pub(crate) fn spectator_camera_tick(&mut self) {
        let Some(watched) = self.spectated_entity() else { return };
        if !self.camera_target_alive(watched) {
            self.set_camera(None);
            return;
        }
        let rot;
        (self.pos, rot) = self.camera_place(watched);
        [self.yaw, self.pitch] = rot;
        if self.sneaking {
            self.set_camera(None);
        }
    }

    /// The watched entity still stands in the world and lives (a dying mob no longer does).
    fn camera_target_alive(&self, e: E) -> bool {
        match e {
            E::Mob(id) => self.mobs.mob_ref_any(id).is_some_and(|m| m.alive()) && self.ent_exists(e),
            E::Other(id) => self.e_alive(e) || self.simulated_body(id).is_some(),
            _ => self.e_alive(e),
        }
    }

    /// Position and rotation of the watched entity.
    fn camera_place(&self, e: E) -> ([f64; 3], [f32; 2]) {
        match e {
            E::Other(id) if let Some(b) = self.simulated_body(id) => (b.pos, b.rot),
            _ => (self.e_pos(e), self.ent_rot(e)),
        }
    }

    /// The entities a spectator can look through though the commands do not find them: a primed
    /// TNT, a falling block, a projectile in flight, a part of the Ender dragon (no client knows a
    /// part by its identifier: the player rides along with it, its view stays its own).
    fn simulated_body(&self, id: i32) -> Option<SimulatedBody> {
        use crate::projectiles::PKind;
        if let Some(e) = self.bs.entities.list.iter().find(|e| e.id == id && !e.removed) {
            return Some(SimulatedBody { pos: e.pos, rot: [0.0; 2], pickable: true });
        }
        if let Some(p) = self.proj.list.iter().find(|p| p.id == id && !p.removed) {
            let pickable =
                matches!(p.kind, PKind::LargeFireball | PKind::WindCharge | PKind::BreezeWindCharge | PKind::ShulkerBullet);
            return Some(SimulatedBody { pos: p.pos, rot: [p.yaw, p.pitch], pickable });
        }
        let (_, b) = self.dragon_part_box(id)?;
        let pos = [(b.min[0] + b.max[0]) / 2.0, b.min[1], (b.min[2] + b.max[2]) / 2.0];
        Some(SimulatedBody { pos, rot: [0.0; 2], pickable: true })
    }

    /// The entity `id` a spectator clicked, if it can be aimed at: any living entity not removed
    /// (another player unless it is a spectator, the dragon by its parts only), what hangs on a
    /// block, vehicles, crystals, cushions, a primed TNT, a falling block and the projectiles that
    /// can be hit back.
    pub(crate) fn aimed_camera_target(&self, id: i32) -> Option<E> {
        let Some(e) = self.e_of_net(id) else {
            let aimable = |c: &crate::lan::ctx::PlayerCtx| c.game_mode != 3 && !c.vit.removed_after_death();
            if self.lan_others_here().any(|c| c.player_id == id && aimable(c)) {
                return Some(E::OtherPlayer(id));
            }
            return self.simulated_body(id).is_some_and(|b| b.pickable).then_some(E::Other(id));
        };
        let ty = self.ent_type(e);
        let short = ty.trim_start_matches("minecraft:");
        let aimable = match e {
            E::Player | E::OtherPlayer(_) | E::Item(_) | E::Orb(_) => false,
            E::Mob(_) => short != "ender_dragon",
            // Aimed at except as a marker.
            E::Other(_) if short == "armor_stand" => {
                self.ent_nbt(e).get("Marker").and_then(rc_proto::nbt::Nbt::as_i64).unwrap_or(0) == 0
            }
            E::Other(_) => {
                matches!(
                    short,
                    "item_frame"
                        | "glow_item_frame"
                        | "painting"
                        | "leash_knot"
                        | "end_crystal"
                        | "interaction"
                        | "mannequin"
                        | "cushion"
                        | "minecart"
                ) || short.ends_with("_boat")
                    || short.ends_with("_raft")
                    || short.ends_with("_minecart")
            }
        };
        aimable.then_some(e)
    }
}
