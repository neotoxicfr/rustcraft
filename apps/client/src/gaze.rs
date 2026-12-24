//! Where the crosshair aims from (`targeting.md` § 1): the eyes and the view of the entity the
//! camera is on, the local player or the one they look through (`set_camera`). The reaches and the
//! item in use stay the local player's.

use crate::App;
use crate::camera::{Shake, UseFov};
use crate::entities::{Entities, Entity, Kind};
use crate::pick::Hit;

#[cfg(test)]
#[path = "tests_ecarts_m35.rs"]
mod tests;

/// Eyes, view and box a targeting starts from, at a fraction of the tick.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gaze {
    /// Eyes and direction of the view at the fraction.
    pub eye: [f64; 3],
    pub dir: [f64; 3],
    /// Eyes and direction of the head at the end of the tick: attack-range targeting leaves from
    /// there, whatever the fraction.
    pub tick_eye: [f64; 3],
    pub head_dir: [f64; 3],
    /// Movement of the tick (attack-range targeting reaches further along it).
    pub velocity: [f64; 3],
    /// Current box: the entity searches start from it.
    pub body: rc_data::Aabb,
    /// Root vehicle (itself when it rides nothing).
    pub root: i32,
    /// The entity looked through, `None` for the local player.
    pub followed: Option<i32>,
}

/// What the clicks of a tick aim at, with the position the entity had then (its own or its
/// part's): the entities move before the clicks are handled, and the server is told where on the
/// entity the hit point was.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Aim {
    pub hit: Hit,
    /// `None` when no entity is aimed at.
    pub feet: Option<[f64; 3]>,
}

impl Aim {
    /// `placed`: position of an entity as the client works it out (attached to a block or not).
    pub fn of(hit: Hit, ents: &Entities, placed: impl Fn(&Entity) -> [f64; 3]) -> Aim {
        let feet = match hit {
            Hit::Entity { id, .. } => feet_of(id, ents, placed),
            _ => None,
        };
        Aim { hit, feet }
    }

    /// Hit point relative to the entity aimed at.
    pub fn offset(&self) -> Option<[f64; 3]> {
        let Hit::Entity { at, .. } = self.hit else { return None };
        self.feet.map(|feet| [at[0] - feet[0], at[1] - feet[1], at[2] - feet[2]])
    }
}

/// Position of the entity or dragon part `id`.
fn feet_of(id: i32, ents: &Entities, placed: impl Fn(&Entity) -> [f64; 3]) -> Option<[f64; 3]> {
    let (e, feet) = ents.aimed(id)?;
    Some(if e.id == id { placed(e) } else { feet })
}

/// Entities attached to a block: their position is worked out from it, like their box, and does
/// not interpolate.
fn attached(e: &Entity) -> bool {
    matches!(e.kind.as_str(), "painting" | "item_frame" | "glow_item_frame" | "leash_knot")
}

/// Feet of `e` at the fraction `pt`; `placed`: its position given with its box.
fn feet_at(e: &Entity, placed: [f64; 3], pt: f32) -> [f64; 3] {
    if attached(e) { placed } else { e.render_pos(pt) }
}

impl Gaze {
    /// Looking through `e`, whose eyes are `eye_height` above its feet: position and box
    /// `placed`, root vehicle `root`. The view is that of the head of a living entity, of the
    /// attachment of a frame, of the entity itself otherwise.
    pub fn through(
        e: &Entity,
        eye_height: f64,
        (placed, body): ([f64; 3], rc_physics::Aabb),
        root: i32,
        pt: f32,
    ) -> Gaze {
        let eyes = |feet: [f64; 3]| [feet[0], feet[1] + eye_height, feet[2]];
        let (yaw, pitch) = e.view_rotation(pt);
        // An entity without a head has it turned south, for the attack-range targeting.
        let head = if e.class == Kind::Other { 0.0 } else { e.head };
        Gaze {
            eye: eyes(feet_at(e, placed, pt)),
            dir: rc_physics::view_vector(pitch, yaw),
            tick_eye: eyes(feet_at(e, placed, 1.0)),
            head_dir: rc_physics::view_vector(e.view_rotation(1.0).1, head),
            velocity: e.velocity,
            body: rc_data::Aabb { min: body.min, max: body.max },
            root,
            followed: Some(e.id),
        }
    }
}

/// Previous position of the local player after a teleport, from which the next frames
/// interpolate: a relative axis moves it by the same offset, an absolute one takes the new value.
pub(crate) fn previous_position(p: &rc_proto_v777::play::PlayerPosition, prev: [f64; 3]) -> [f64; 3] {
    crate::resolve_teleport(p, prev, [0.0; 3], 0.0, 0.0).0
}

/// `camera_distance` attribute of a living entity the server never sent it for.
fn default_camera_distance(kind: &str) -> f64 {
    match kind {
        "ender_dragon" | "giant" => 16.0,
        "ghast" | "happy_ghast" => 8.0,
        _ => 4.0,
    }
}

/// Third-person pull-back asked for by a living entity: its scale × its `camera_distance`, in
/// single precision like the game, which does not apply the age scale here.
pub(crate) fn pull_back(e: &Entity, attribute_names: &[String]) -> f64 {
    let dist = e.synced_attribute(attribute_names, "minecraft:camera_distance");
    let dist = dist.unwrap_or_else(|| default_camera_distance(&e.kind)).clamp(0.0, 32.0);
    f64::from(e.attribute_scale() * dist as f32)
}

/// Pull-back of the camera looking through `e`, which rides `vehicle`: the longer of its own (4
/// when it is not living) and of its living vehicle's.
fn pull_back_through(e: &Entity, vehicle: Option<&Entity>, attribute_names: &[String]) -> f64 {
    let own = if e.class == Kind::Other { 4.0 } else { pull_back(e, attribute_names) };
    let mount = vehicle.filter(|v| v.class != Kind::Other);
    mount.map_or(own, |v| own.max(pull_back(v, attribute_names)))
}

/// What shakes the view when looking through `e`: its own wounds and death (living entities),
/// and its walk if it is a player. The game never makes the walked distance of another player
/// grow: only the tilt of the swing remains.
fn shake_through(e: &Entity, pt: f32) -> Shake {
    if e.class == Kind::Other {
        return Shake::default();
    }
    // Only a player remembers where a wound came from.
    let player = e.kind == "player";
    Shake {
        hurt: (e.hurt_time > 0).then_some((e.hurt_time as f32 - pt, if player { e.hurt_dir } else { 0.0 })),
        // The counter holds one more than the ticks spent dying.
        death: e.dying().then_some((e.death_time - 1).max(0) as f32 + pt),
        stride: player.then_some((0.0, e.bob_o + (e.bob - e.bob_o) * pt)),
    }
}

impl App {
    /// Entity whose eyes the frame is seen through, `None` for the local player's own.
    pub(crate) fn looked_through(&self) -> Option<&Entity> {
        self.camera_entity().filter(|_| !self.free_cam)
    }

    /// Current eyes of the local player, whatever the camera is on: their attack and brush reaches
    /// are measured from there.
    pub(crate) fn player_eyes(&self) -> [f64; 3] {
        let p = self.player.pos;
        [p[0], p[1] + self.player.eye_height(), p[2]]
    }

    /// Position and box of an entity, worked out from its block when it is attached to one.
    fn placed_box(&self, e: &Entity) -> ([f64; 3], rc_physics::Aabb) {
        let ents = self.renderer.as_ref().and_then(|r| r.entities.as_ref());
        let painting = |v: i32| ents.and_then(|r| r.painting_size(v));
        e.bounding_box(self.dims_table(), &painting, crate::debug_render::framed_map(e, &self.component_ids))
    }

    /// What the clicks of the tick aim at.
    pub(crate) fn aim(&self) -> Aim {
        Aim::of(self.pick_at(1.0), &self.entities, |e| self.placed_box(e).0)
    }

    /// Position of the entity or dragon part `id`.
    pub(crate) fn aimed_feet(&self, id: i32) -> Option<[f64; 3]> {
        feet_of(id, &self.entities, |e| self.placed_box(e).0)
    }

    /// Feet at the fraction `pt` of the entity looked through.
    pub(crate) fn followed_feet(&self, e: &Entity, pt: f32) -> [f64; 3] {
        feet_at(e, self.placed_box(e).0, pt)
    }

    /// Where the crosshair aims from at the fraction `pt` of the tick.
    pub(crate) fn gaze(&self, pt: f64) -> Gaze {
        if let Some(e) = self.looked_through() {
            let eye_height = f64::from(e.size(self.dims_table()).eye);
            return Gaze::through(e, eye_height, self.placed_box(e), self.root_vehicle(e.id), pt as f32);
        }
        let on_player = self.positioned && !self.free_cam;
        let p = self.player.pos;
        let eye_height = self.player.eye_height();
        let eyes = |feet: [f64; 3]| {
            if on_player { [feet[0], feet[1] + eye_height, feet[2]] } else { self.eye }
        };
        let between_ticks = std::array::from_fn(|a| self.prev_pos[a] + (p[a] - self.prev_pos[a]) * pt);
        // The rotation of a boat reaches the view over the tick, the mouse at once; the head only
        // turns to the view once per tick.
        let turn_left = if on_player { self.riding.turn * (1.0 - pt as f32) } else { 0.0 };
        let head = self.entities.me.as_ref().filter(|_| on_player).map_or(self.yaw, |me| me.head);
        Gaze {
            eye: eyes(between_ticks),
            dir: rc_physics::view_vector(self.pitch, self.yaw - turn_left),
            tick_eye: eyes(p),
            head_dir: rc_physics::view_vector(self.pitch, head),
            velocity: self.player.vel,
            body: self.camera_box(),
            root: self.camera_root(),
            followed: None,
        }
    }

    /// Third-person pull-back of the camera looking through `e`.
    pub(crate) fn followed_pull_back(&self, e: &Entity) -> f64 {
        let vehicle = e.vehicle.and_then(|v| self.entities.map.get(&v));
        pull_back_through(e, vehicle, &self.attr_names)
    }

    /// What shakes the view of the frame when looking through another entity.
    pub(crate) fn followed_shake(&self, pt: f32) -> Option<Shake> {
        self.looked_through().map(|e| shake_through(e, pt))
    }

    /// Field of view modifier asked for by the entity looked through: that of another player
    /// (their walking speed, bow or spyglass; the client never learns that they fly), none for
    /// another entity.
    pub(crate) fn followed_fov_modifier(&self) -> Option<f32> {
        let e = self.looked_through()?;
        if e.kind != "player" {
            return Some(1.0);
        }
        let speed = e.synced_attribute(&self.attr_names, "minecraft:movement_speed").unwrap_or(0.1);
        let used = crate::entity_render::item_in_use(e).map(|(hand, ticks)| (self.held_name_of(e, hand), ticks));
        Some(self.camera.fov_modifier(false, speed, 0.1, UseFov::of(used)))
    }

    /// Id of the item an entity holds in `hand` (empty without an item).
    fn held_name_of(&self, e: &Entity, hand: usize) -> &str {
        let item = e.equipment[hand].as_ref().and_then(|s| usize::try_from(s.item).ok());
        item.and_then(|i| self.item_names.get(i)).map_or("", String::as_str)
    }

    /// Id of the main hand item of the entity the crosshair aims from: some blocks are only aimed
    /// at with their own item in hand.
    pub(crate) fn aiming_item(&self) -> &str {
        match self.looked_through() {
            Some(e) if e.class == Kind::Other => "",
            Some(e) => self.held_name_of(e, 0),
            None => self.held_name(),
        }
    }

    /// Whether an entity counts as a creative player for the reaches of an item; `None`: not a
    /// player.
    pub(crate) fn creative_looker(&self) -> Option<bool> {
        match self.looked_through() {
            None => Some(self.env.game_mode == 1),
            Some(e) if e.kind == "player" => Some(self.players.map.get(&e.uuid).is_some_and(|p| p.game_mode == 1)),
            Some(_) => None,
        }
    }
}
