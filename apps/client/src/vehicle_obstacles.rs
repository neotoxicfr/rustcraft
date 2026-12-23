//! Entities that stop a vehicle on this client: a piloted boat, a boat or minecart a piston pushes,
//! and the box of a boat about to be placed. Everything solid stops it, and everything that can be
//! pushed, except what rides it. A piloted living mount only meets the solid ones, like the player.

use rc_physics::Aabb;
use rc_proto_v777::entity::Meta;

use crate::entities::{Entities, Entity, Kind};
use crate::entity_motion::Colliders;

/// Whether entity `e` stops a vehicle: boats, rafts, minecarts, living shulkers and still happy
/// ghasts always; the other living entities while they can be pushed. `spectator`: a player in
/// that mode; `climbing`: its feet are on a ladder or the like.
fn stops_vehicle(e: &Entity, spectator: bool, climbing: impl FnOnce() -> bool) -> bool {
    if e.facts.vehicle_like {
        return true;
    }
    let k = e.kind.as_str();
    if e.class == Kind::Other || e.death_time > 0 || spectator || matches!(k, "bat" | "armor_stand") {
        return false;
    }
    let equine =
        ["horse", "donkey", "mule", "skeleton_horse", "zombie_horse", "camel", "camel_husk", "llama", "trader_llama"];
    match k {
        "parrot" | "shulker" => true,
        "happy_ghast" if !e.baby() && e.meta_bool(18) => true,
        _ if equine.contains(&k) && !e.passengers.is_empty() => false,
        // A creaking under someone's gaze, a warden coming out of the ground or going back.
        "creaking" if matches!(e.meta.get(&16), Some(Meta::Bool(false))) => false,
        "warden" if matches!(e.pose(), 13 | 14) => false,
        _ => !climbing(),
    }
}

/// Boxes of the entities for which `stops` answers yes, within `near`, that do not ride with
/// `vehicle`.
fn boxes(ents: &Entities, vehicle: i32, near: &Aabb, stops: impl Fn(&Entity) -> bool) -> Colliders {
    let aboard = |id: i32, e: &Entity| id == vehicle || e.vehicle.is_some() && ents.root_vehicle_of(id, true) == vehicle;
    let boxed = |e: &Entity| {
        if e.kind == "shulker" { e.shulker_box() } else { e.bounding_box(&ents.dims, &|_| None, false).1 }
    };
    let found = ents.map.iter().filter(|(_, e)| boxed(e).intersects(near)).filter(|&(&id, e)| !aboard(id, e) && stops(e));
    Colliders::of(found.map(|(_, e)| boxed(e)))
}

impl crate::App {
    /// [`stops_vehicle`] for an entity of this world.
    pub(crate) fn stops_vehicle(&self, e: &Entity) -> bool {
        let spectator = e.kind == "player" && self.players.map.get(&e.uuid).is_some_and(|p| p.game_mode == 3);
        let state = |y: i32| self.act_state([e.pos[0].floor() as i32, y, e.pos[2].floor() as i32]);
        let feet = e.pos[1].floor() as i32;
        stops_vehicle(e, spectator, || self.phys.climbed(state(feet), || state(feet - 1)))
    }

    /// Entities that `mount` runs into when this client moves it: steered here, or pushed by a
    /// piston.
    pub(crate) fn mount_colliders(&self, mount: i32) -> Colliders {
        colliders_of(&self.entities, mount, |e| self.stops_vehicle(e))
    }
}

/// Entities that `mount` runs into: for a boat or a minecart those for which `stops` answers yes,
/// for anything else the solid ones.
fn colliders_of(ents: &Entities, mount: i32, stops: impl Fn(&Entity) -> bool) -> Colliders {
    let Some(e) = ents.map.get(&mount).filter(|e| e.facts.vehicle_like) else {
        return crate::entity_motion::colliders(ents, Some(mount), None);
    };
    // Farther than a tick can take it, pushes included.
    let b = e.bounding_box(&ents.dims, &|_| None, false).1;
    let reach = e.velocity.map(|v| v.abs() + 4.0);
    let near = Aabb {
        min: std::array::from_fn(|a| b.min[a] - reach[a]),
        max: std::array::from_fn(|a| b.max[a] + reach[a]),
    };
    boxes(ents, mount, &near, stops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_client::EntityEvent;
    use rc_proto_v777::entity::AddEntity;

    const KINDS: [&str; 10] = [
        "minecraft:oak_boat",
        "minecraft:minecart",
        "minecraft:cow",
        "minecraft:bat",
        "minecraft:armor_stand",
        "minecraft:horse",
        "minecraft:creaking",
        "minecraft:warden",
        "minecraft:item",
        "minecraft:player",
    ];

    fn world(kinds: &[&str]) -> Entities {
        let dims = vec![[1.0, 1.0, 0.5, 0.0]; KINDS.len()];
        let mut ents = Entities { type_names: KINDS.map(String::from).to_vec(), dims, local: 999, ..Default::default() };
        for (i, k) in kinds.iter().enumerate() {
            let kind = KINDS.iter().position(|n| n.strip_prefix("minecraft:") == Some(k)).expect("known kind") as i32;
            let id = i as i32 + 1;
            ents.apply(EntityEvent::Add(Box::new(AddEntity {
                id,
                uuid: id as u128,
                kind,
                pos: [2.0 * i as f64, 64.0, 0.0],
                velocity: [0.0; 3],
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                data: 0,
            })));
        }
        ents
    }

    fn stops(e: &Entity) -> bool {
        stops_vehicle(e, false, || false)
    }

    /// What can be pushed stops the boat; a bat, an armor stand and an item do not. Before, the
    /// piloted boat went through every animal and minecart and the server sent it back.
    #[test]
    fn what_can_be_pushed_stops_a_vehicle() {
        for (kind, want) in [
            ("oak_boat", true),
            ("minecart", true),
            ("cow", true),
            ("player", true),
            ("bat", false),
            ("armor_stand", false),
            ("item", false),
        ] {
            assert_eq!(stops(&world(&[kind]).map[&1]), want, "{kind}");
        }
    }

    /// States that let the vehicle through: dead, on a ladder, a spectator, a ridden horse, a
    /// frozen creaking, a warden coming out of the ground.
    #[test]
    fn what_cannot_be_pushed_for_now_lets_a_vehicle_through() {
        let ents = world(&["cow", "player", "horse", "creaking", "warden"]);
        let of = |id: i32, change: &dyn Fn(&mut Entity)| {
            let mut ents = world(&["cow", "player", "horse", "creaking", "warden"]);
            let e = ents.map.get_mut(&id).expect("spawned");
            change(e);
            stops(&ents.map[&id])
        };
        assert!((1..=5).all(|id| stops(&ents.map[&id])));
        assert!(!of(1, &|e| e.death_time = 1), "dying cow");
        assert!(!stops_vehicle(&ents.map[&1], false, || true), "cow on a ladder");
        assert!(!stops_vehicle(&ents.map[&2], true, || false), "spectator");
        assert!(!of(3, &|e| e.passengers = vec![1]), "ridden horse");
        assert!(!of(4, &|e| e.meta.insert(16, Meta::Bool(false))), "creaking under a gaze");
        assert!(of(4, &|e| e.meta.insert(16, Meta::Bool(true))), "free creaking");
        assert!(!of(5, &|e| e.meta.insert(6, Meta::Pose(13))), "emerging warden");
    }

    /// A cow stops every boat and minecart this client moves, one a piston pushes included, never
    /// another creature. Before: only the boat the player steers.
    #[test]
    fn a_cow_stops_any_vehicle_but_no_creature() {
        for (kind, met) in [("oak_boat", 1), ("minecart", 1), ("horse", 0)] {
            assert_eq!(colliders_of(&world(&[kind, "cow"]), 1, stops).len(), met, "{kind}");
        }
    }

    /// Neither the vehicle, nor what rides it, nor what is far away is an obstacle.
    #[test]
    fn riders_and_far_entities_are_no_obstacles() {
        let mut ents = world(&["oak_boat", "cow", "cow", "cow"]);
        let near = Aabb { min: [-3.0, 63.0, -3.0], max: [4.5, 66.0, 3.0] };
        // Cows at 2, 4 and 6 blocks: the last one is out of reach.
        assert_eq!(boxes(&ents, 1, &near, stops).len(), 2);
        ents.apply(EntityEvent::Passengers { vehicle: 1, passengers: vec![2] });
        assert_eq!(boxes(&ents, 1, &near, stops).len(), 1);
    }
}
