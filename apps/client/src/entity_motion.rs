//! Motion of small entities simulated on the client between two server resyncs
//! (`docs/specs/entities-objects.md`, "client-side motion"): dropped items, experience
//! orbs, falling blocks, primed TNT. The game moves them itself on every tick
//! with the same physics as the server (`rc_physics::body`); the server only sends their
//! position every 10 to 20 ticks and their velocity when it changes. Without this, a dropped
//! item would stay frozen at the spawn point then jump to the arrival point.

use rc_physics::Aabb;
use rc_physics::body::{Body, Follow, Heft};

use crate::entities::Entities;

/// Kinds simulated here.
pub(crate) fn simulated(kind: &str) -> bool {
    matches!(kind, "item" | "experience_orb" | "falling_block" | "tnt")
}

/// Gravity and slowing block of a simulated kind moved by something else (piston, shulker).
pub(crate) fn heft(kind: &str) -> Heft {
    match kind {
        "item" => Heft::ITEM,
        "experience_orb" => Heft::ORB,
        _ => Heft::BLOCK,
    }
}

/// The push of one opening shulker or shulker box during a tick.
pub(crate) struct LidPush {
    /// Zone its opening sweeps.
    pub area: Aabb,
    /// Movement of what is found there.
    pub by: [f64; 3],
    /// What the shulker rides, which it does not push.
    pub vehicle: Option<i32>,
}

/// Opening of the shulkers (their collision box depends on it), and for each one that opens
/// further this tick, the zone its opening sweeps and the movement of what is found there.
pub(crate) fn shulker_peeks(ents: &mut Entities) -> Vec<LidPush> {
    let mut out = Vec::new();
    for e in ents.map.values_mut().filter(|e| e.kind == "shulker") {
        let target = f32::from(e.meta_byte(17)) * 0.01;
        let old = e.peek;
        if e.peek > target {
            e.peek = (e.peek - 0.05).clamp(target, 1.0);
        } else if e.peek < target {
            e.peek = (e.peek + 0.05).clamp(0.0, target);
        } else {
            continue;
        }
        let (from, to) = (crate::entities::shulker_physical(old), crate::entities::shulker_physical(e.peek));
        let push = (to - from) * e.attribute_scale();
        if push > 0.0 {
            let by = e.shulker_step().map(|s| f64::from(s as f32 * push));
            out.push(LidPush { area: e.shulker_zone(from, to), by, vehicle: e.vehicle });
        }
    }
    out
}

/// Pushes of the opening shulkers (`zones` from [`shulker_peeks`]) applied to the local
/// player (`me`, if they can be pushed) and to the bodies simulated here, with collisions.
pub(crate) fn shulker_push(
    ents: &mut Entities,
    zones: &[LidPush],
    me: Option<(&mut rc_physics::Player, &dyn rc_physics::World)>,
    w: &dyn rc_physics::World,
    t: &rc_physics::Tables,
) {
    if let Some((p, pw)) = me {
        for LidPush { area, by: d, .. } in zones {
            if p.bounding_box().intersects(area) {
                p.shove(*d, pw, t);
            }
        }
    }
    for e in ents.map.values_mut().filter(|e| simulated(&e.kind) && e.vehicle.is_none()) {
        let k = heft(&e.kind);
        let Some(b) = e.motion.as_deref_mut() else { continue };
        (b.pos, b.vel, b.on_ground) = (e.pos, e.velocity, e.on_ground);
        for LidPush { area, by: d, .. } in zones {
            if b.bounding_box().intersects(area) {
                b.shove(*d, w, t, k);
            }
        }
        (e.pos, e.velocity, e.on_ground) = (b.pos, b.vel, b.on_ground);
    }
}

/// Pseudo-random draw in [0, 1) (orbs in lava: the exact value is specific to
/// each client in the game too).
fn rand01(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

/// What a client tick of the simulated bodies reads and reports besides the entities and the world.
pub(crate) struct MotionContext<'a> {
    /// Local player (id, feet, eye height, alive and not spectator).
    pub me: Follow,
    /// Fast lava in this dimension.
    pub fast_lava: bool,
    /// The player of a UUID is a spectator.
    pub spectator: &'a dyn Fn(u128) -> bool,
    /// Particles, for the smoke of a burning TNT fuse.
    pub particles: &'a mut crate::particles::Particles,
    /// Told of the block (and its state) under each body on the ground, whose step effect the
    /// game runs on the client too.
    pub stepped_on: &'a mut dyn FnMut([i32; 3], u32),
}

thread_local! {
    /// Players orbs can follow, kept between ticks so that the list does not allocate again.
    static PLAYERS: std::cell::RefCell<Vec<Follow>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Emptied buffers of [`Colliders`], handed back to the next call of [`colliders`].
    static SPARE_BOXES: std::cell::RefCell<Vec<Vec<Aabb>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// One client tick of the simulated bodies.
pub(crate) fn tick(ents: &mut Entities, w: &dyn rc_physics::World, t: &rc_physics::Tables, cx: MotionContext) {
    static SEED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    let mut seed = SEED.load(std::sync::atomic::Ordering::Relaxed);
    // Players that orbs can follow (the nearest-player search ignores spectators,
    // a dying follow stays followed).
    // Only orbs read the list: it stays empty (and the kept buffer untouched) without any.
    let mut players = PLAYERS.take();
    players.clear();
    if ents.map.values().any(|e| e.kind == "experience_orb") {
        players.push(cx.me);
        for (id, e) in &ents.map {
            if e.kind == "player" {
                let eye = f64::from(e.size(&ents.dims).eye);
                let (spectator, dead) = ((cx.spectator)(e.uuid), !e.alive());
                players.push(Follow { id: *id, pos: e.pos, eye, spectator, dead });
            }
        }
    }
    let mut gone = Vec::new();
    for (&id, e) in ents.map.iter_mut() {
        if !simulated(&e.kind) || e.vehicle.is_some() {
            continue;
        }
        let (no_gravity, fuse0) = (e.meta_bool(5), e.meta_int(8).unwrap_or(80));
        let body = e.motion.get_or_insert_with(|| {
            let d = usize::try_from(e.kind_id).ok().and_then(|i| ents.dims.get(i)).copied();
            let (wd, h, eye) = match e.kind.as_str() {
                "item" => (0.25, 0.25, 0.2125),
                "experience_orb" => (0.5, 0.5, 0.425),
                "tnt" => (0.98, 0.98, 0.15),
                _ => (0.98, 0.98, 0.833),
            };
            let (wd, h, eye) = d.map_or((wd, h, eye), |d| (f64::from(d[0]), f64::from(d[1]), f64::from(d[2])));
            Box::new(Body::new(e.pos, e.velocity, wd, h, eye))
        });
        // State received from the server (position resyncs, velocity, ground) taken back before the tick.
        body.pos = e.pos;
        body.vel = e.velocity;
        body.on_ground = e.on_ground;
        body.no_gravity = no_gravity;
        body.fast_lava = cx.fast_lava;
        let age = i32::try_from(e.age).unwrap_or(i32::MAX);
        match e.kind.as_str() {
            "item" => body.tick_item(w, t, age, id),
            "falling_block" => body.tick_falling_block(w, t),
            "tnt" => {
                let mut fuse = fuse0;
                let alive = body.tick_tnt(w, t, &mut fuse);
                e.meta.insert(8, rc_packets::entity::Meta::Int(fuse));
                if alive {
                    // Burning fuse: one smoke per tick above the center.
                    let at = [body.pos[0], body.pos[1] + 0.5, body.pos[2]];
                    let smoke = crate::particles::Kind::Smoke;
                    cx.particles.spawn(smoke, &crate::particles::Options::default(), at, [0.0; 3]);
                } else {
                    gone.push(id);
                }
            }
            _ => {
                let r = [rand01(&mut seed), rand01(&mut seed), rand01(&mut seed), rand01(&mut seed)];
                body.tick_orb(w, t, &players, r);
            }
        }
        if let Some((p, s)) = body.stepped_on {
            (cx.stepped_on)(p, s);
        }
        let (pos, vel, ground, moved) = (body.pos, body.vel, body.on_ground, body.moved);
        let (r, h) = (body.width / 2.0, body.height);
        if e.kind == "experience_orb" && moved != [0.0; 3] {
            // Interpolated orb: the target follows the simulated movement (if the room is free).
            let free = |p: [f64; 3]| {
                let b = rc_physics::Aabb { min: [p[0] - r, p[1], p[2] - r], max: [p[0] + r, p[1] + h, p[2] + r] };
                rc_physics::is_free(w, &b)
            };
            e.predict(moved, free);
        }
        e.pos = pos;
        e.velocity = vel;
        e.on_ground = ground;
    }
    SEED.store(seed, std::sync::atomic::Ordering::Relaxed);
    PLAYERS.set(players);
    for id in gone {
        ents.map.remove(&id);
    }
}

/// Boxes of the solid entities known to the client (boats and rafts, living shulkers depending on
/// their opening, adult living happy ghasts that are immobilized, or under a player `viewer_y` who
/// is above their box), except entity `exclude` (the moving vehicle).
pub(crate) fn colliders(ents: &Entities, exclude: Option<i32>, viewer_y: Option<f64>) -> Colliders {
    let mut out = Colliders(SPARE_BOXES.with_borrow_mut(Vec::pop).unwrap_or_default());
    for (&id, e) in &ents.map {
        if Some(id) == exclude {
            continue;
        }
        let k = e.kind.as_str();
        let boat = k.ends_with("boat") || k.ends_with("raft");
        if !(boat || k == "shulker" || k == "happy_ghast") {
            continue;
        }
        if k == "shulker" {
            if !e.alive() {
                continue;
            }
            // Scaled cube pushed toward the face opposite the attachment (`Entity::shulker_box`).
            out.0.push(e.shulker_box());
            continue;
        }
        // Current box (type size, baby and scale attribute included).
        let b = e.bounding_box(&ents.dims, &|_| None, false).1;
        if k == "happy_ghast" {
            let ok = e.alive() && !e.baby() && (viewer_y.is_some_and(|y| y >= b.max[1]) || e.meta_bool(18));
            if !ok {
                continue;
            }
        }
        out.0.push(b);
    }
    out
}

/// Boxes returned by [`colliders`]: read as a slice, and the buffer goes back to the spare ones
/// when dropped, so that the calls of a tick (several, while a boat or a shulker is loaded) do
/// not allocate once the first one has.
pub(crate) struct Colliders(Vec<rc_physics::Aabb>);

impl Colliders {
    /// The boxes of `it`, in a spare buffer.
    pub(crate) fn of(it: impl Iterator<Item = rc_physics::Aabb>) -> Self {
        let mut out = Colliders(SPARE_BOXES.with_borrow_mut(Vec::pop).unwrap_or_default());
        out.0.extend(it);
        out
    }
}

impl std::ops::Deref for Colliders {
    type Target = [rc_physics::Aabb];
    fn deref(&self) -> &[rc_physics::Aabb] {
        &self.0
    }
}

impl Drop for Colliders {
    fn drop(&mut self) {
        let mut spare = std::mem::take(&mut self.0);
        spare.clear();
        // Few calls overlap (a tick holds two at most); more would only be hoarded capacity.
        if spare.capacity() > 0 {
            let _ = SPARE_BOXES.try_with(|s| {
                let mut s = s.borrow_mut();
                if s.len() < 4 {
                    s.push(spare);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_client::EntityEvent;
    use rc_packets::entity::{AddEntity, Meta};

    /// Empty world (air everywhere).
    struct Air;

    impl rc_physics::World for Air {
        fn state(&self, _: i32, _: i32, _: i32) -> Option<u32> {
            Some(0)
        }
        fn collision(&self, _: i32, _: i32, _: i32, _: &mut Vec<Aabb>) -> bool {
            false
        }
    }

    /// A shulker of scale 2 on the floor opening completely (data 17 = 100) sweeps 2 blocks
    /// upward: the local player standing on it and an item lying on it rise by 2, a player
    /// beside it stays. Before: the client only moved the opening.
    #[test]
    fn opening_shulker_lifts_the_local_player_and_bodies() {
        let d = rc_data::load_or_prepare(rc_data::game::VERSION, |_| {}).expect("game data missing");
        let t = rc_physics::Tables::new(&d);
        let mut ents = Entities {
            type_names: vec!["minecraft:shulker".into(), "minecraft:item".into()],
            ..Default::default()
        };
        for (id, kind, pos) in [(1, 0, [0.5, 64.0, 0.5]), (2, 1, [0.5, 66.0, 0.5])] {
            let add = AddEntity { id, uuid: id as u128, kind, pos, velocity: [0.0; 3], pitch: 0.0, yaw: 0.0, head_yaw: 0.0, data: 0 };
            ents.apply(EntityEvent::Add(Box::new(add)));
        }
        let sh = ents.map.get_mut(&1).expect("shulker");
        sh.meta.insert(17, Meta::Byte(100));
        sh.scale = 2.0;
        let item = ents.map.get_mut(&2).expect("item");
        let mut b = Body::new(item.pos, [0.0; 3], 0.25, 0.25, 0.2125);
        b.no_gravity = true;
        item.motion = Some(Box::new(b));
        let mut on = rc_physics::Player::new([0.5, 66.0, 0.5], 0.0, 0.0);
        let aside = rc_physics::Player::new([3.5, 66.0, 0.5], 0.0, 0.0);
        for _ in 0..25 {
            let zones = shulker_peeks(&mut ents);
            assert!(!zones.iter().any(|z| aside.bounding_box().intersects(&z.area)), "player beside the shulker swept");
            shulker_push(&mut ents, &zones, Some((&mut on, &Air)), &Air, &t);
        }
        assert!((ents.map[&1].peek - 1.0).abs() < 1e-6, "shulker not open");
        assert!((on.pos[1] - 68.0).abs() < 1e-4, "player on the shulker at {}", on.pos[1]);
        assert!((ents.map[&2].pos[1] - 68.0).abs() < 1e-4, "item at {}", ents.map[&2].pos[1]);
    }

    /// Gravity and slowing block of the kinds moved by a piston or a shulker: TNT and falling
    /// blocks read the slowing block half a block down, like their own tick.
    #[test]
    fn heft_per_kind() {
        assert_eq!(heft("item"), Heft::ITEM);
        assert_eq!(heft("experience_orb"), Heft::ORB);
        assert_eq!(heft("tnt").slow_h, 0.500_001);
        assert_eq!(heft("falling_block"), Heft::BLOCK);
    }

    /// The solid boxes of a tick are read from a buffer handed back by the previous call: a
    /// loaded, motionless boat used to cost a new allocation per call. The boxes themselves are
    /// the same whatever the buffer held before.
    #[test]
    fn colliders_reuse_the_buffer_of_the_previous_call() {
        let mut ents = Entities { type_names: vec!["minecraft:oak_boat".into()], ..Default::default() };
        for id in 1..=5 {
            let at = [f64::from(id) * 4.0, 64.0, 0.5];
            let add = AddEntity { id, uuid: id as u128, kind: 0, pos: at, velocity: [0.0; 3], pitch: 0.0, yaw: 0.0, head_yaw: 0.0, data: 0 };
            ents.apply(EntityEvent::Add(Box::new(add)));
        }
        let first = colliders(&ents, None, None);
        assert_eq!(first.len(), 5, "one box per boat");
        let boxes: Vec<_> = first.to_vec();
        drop(first);
        // Nothing solid left: the answer is empty but the capacity of the first call is kept.
        let empty = colliders(&Entities::default(), None, None);
        assert!(empty.is_empty());
        assert!(empty.0.capacity() >= 5, "buffer not handed back (capacity {})", empty.0.capacity());
        drop(empty);
        let again = colliders(&ents, None, None);
        let sorted = |v: &[Aabb]| {
            let mut v = v.to_vec();
            v.sort_by(|a, b| a.min[0].total_cmp(&b.min[0]));
            v
        };
        assert_eq!(sorted(&again), sorted(&boxes));
        // Two live answers at once (as in a tick) never share a buffer.
        let other = colliders(&ents, Some(1), None);
        assert_eq!((again.len(), other.len()), (5, 4));
    }

    /// The list of players that orbs follow is kept between ticks (it used to be a new `Vec`
    /// per tick, even without any orb), and an orb still finds the local player in it.
    #[test]
    fn tick_keeps_the_player_list_for_orbs() {
        let d = rc_data::load_or_prepare(rc_data::game::VERSION, |_| {}).expect("game data missing");
        let t = rc_physics::Tables::new(&d);
        let mut ents = Entities { type_names: vec!["minecraft:experience_orb".into()], ..Default::default() };
        let add = AddEntity { id: 7, uuid: 7, kind: 0, pos: [0.5, 66.0, 0.5], velocity: [0.0; 3], pitch: 0.0, yaw: 0.0, head_yaw: 0.0, data: 0 };
        ents.apply(EntityEvent::Add(Box::new(add)));
        let me = Follow { id: 1, pos: [0.5, 64.0, 0.5], eye: 1.62, spectator: false, dead: false };
        let mut particles = crate::particles::Particles::new(crate::particles::tests::assets(), &d);
        let mut stepped = |_: [i32; 3], _: u32| {};
        let spectator = |_: u128| false;
        PLAYERS.set(Vec::new());
        // The first tick of an orb only registers it: the second one moves it.
        for _ in 0..2 {
            let cx = MotionContext { me, fast_lava: false, spectator: &spectator, particles: &mut particles, stepped_on: &mut stepped };
            tick(&mut ents, &Air, &t, cx);
        }
        assert!(PLAYERS.with_borrow(Vec::capacity) >= 1, "list dropped after the tick");
        assert!(ents.map[&7].velocity != [0.0; 3] || ents.map[&7].pos != [0.5, 66.0, 0.5], "orb did not move");
    }
}
