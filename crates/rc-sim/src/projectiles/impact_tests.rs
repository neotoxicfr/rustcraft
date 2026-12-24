//! Projectile impacts on a new flat world: the shooter's last victim (arrow, wind
//! charge, not the trident), enderman that dodges without sending the projectile back, thrown
//! potions on the enderman, axolotl rehydration, rocket against a honey block, shulker bullet
//! that sends back a projectile deflectable according to its momentum; the bobber against a
//! minecart and a guest, its catch and criterion; a piercing arrow's guest victim; rotation
//! interpolation; chunk loading around a pearl.

use std::path::PathBuf;
use std::sync::Arc;

use super::fishing::HookState;
use super::physics::{BlockHit, EntityHit, Hit, Target};
use super::{PKind, Proj};
use crate::blocks::probe::Probe;
use crate::mobs::end::bullet::BulletState;
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::newworld::{NewWorld, Preset, create_world};
use crate::player::Stack;

/// The flat world of the tests; `None` (test skipped, or a failure under
/// `RUSTCRAFT_OPT_REQUIRE=1`) without the 26.3 data cache or client jar.
fn open(tag: &str) -> Option<(Probe, PathBuf)> {
    let data = Arc::new(rc_testdata::version_data()?);
    rc_testdata::need(crate::registries::client_jar(&data), "26.3 client jar")?;
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-projimpact-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    let mut p = Probe::open(&dir, data);
    p.s.pos = [0.5, -60.0, 0.5];
    // Chunks generated over ±48: the enderman's teleports (±32) find the ground.
    let want: Vec<(i32, i32)> = (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, z))).collect();
    p.s.ensure_loaded(&want);
    let t = std::time::Instant::now();
    while !want.iter().all(|c| p.s.chunks.get(c).is_some_and(Option::is_some)) {
        assert!(t.elapsed().as_secs() < 300, "anti-hang guard: flat world generation stuck for 300 s");
        p.s.poll_gen();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Some((p, dir))
}

/// [`open`] with the data pack `pack` (path, text) installed as `datapacks/t`.
fn open_with_pack(tag: &str, pack: &[(&str, &str)]) -> Option<(Probe, PathBuf)> {
    let (p, dir) = open(tag)?;
    let data = p.s.data.clone();
    drop(p);
    for (path, text) in pack {
        let file = dir.join("datapacks").join("t").join(path);
        std::fs::create_dir_all(file.parent().expect("pack folder")).expect("pack folder");
        std::fs::write(file, text).expect("pack file");
    }
    Some((crate::tests_g3f13::reopen(&dir, data), dir))
}

const PACK_FORMAT: &str = r#"{"pack":{"description":"t","pack_format":121,"min_format":121,"max_format":121}}"#;

fn adv(p: &Probe, id: &str) -> usize {
    *p.s.prog.tree.index.get(id).unwrap_or_else(|| panic!("advancement {id} absent from the tree"))
}

/// The guest `name` added at `pos`: its entity id, and its side of the connection (kept while
/// the guest must stay).
fn guest(p: &mut Probe, name: &str, pos: [f64; 3]) -> (i32, crossbeam_channel::Sender<Vec<u8>>) {
    let keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, name, pos);
    (guest_ctx(p, name).player_id, keep)
}

fn guest_ctx<'a>(p: &'a mut Probe, name: &str) -> &'a mut crate::lan::ctx::PlayerCtx {
    let l = p.s.lan.as_mut().expect("LAN open");
    let g = l.guests.iter_mut().find(|g| g.name == name).expect("guest");
    g.ctx.as_mut().expect("guest state")
}

/// The host holding a fishing rod casts its bobber.
fn cast(p: &mut Probe) -> Stack {
    let rod = stack("minecraft:fishing_rod");
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(rod.clone());
    assert!(p.s.fishing_rod_use(0), "rod used");
    assert!(p.s.own_hook().is_some(), "bobber cast");
    rod
}

fn finish(p: Probe, dir: PathBuf) {
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

fn potion(id: &str, name: &str) -> Stack {
    let mut s = stack(id);
    crate::items::set_component(
        &mut s,
        "minecraft:potion_contents",
        rc_proto::nbt::Nbt::Compound(vec![("potion".into(), rc_proto::nbt::Nbt::String(name.into()))]),
    );
    s
}

fn mob(p: &mut Probe, k: Kind, pos: [f64; 3], health: f32) -> i32 {
    let mut m = p.s.new_mob(k, pos, 0.0);
    m.persistent = true;
    m.health = health;
    // Fixed seed (a new mob's is drawn from the clock): the enderman's teleports repeat.
    m.rng = crate::mobs::jrand::JRand::new(42);
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn living(id: i32, pos: [f64; 3]) -> EntityHit {
    EntityHit { ent: Target::Living(Ent::Mob(id)), loc: pos }
}

fn ground(pos: [f64; 3]) -> Hit {
    let b = [pos[0].floor() as i32, -61, pos[2].floor() as i32];
    Hit::Block(BlockHit { loc: [pos[0], -60.0, pos[2]], pos: b, face: 1, inside: false, border: false })
}

/// Arrow and wind charge of the player: the target becomes their last victim, dated with their
/// tick counter (the tamed wolf then attacks this target); a non-living target
/// clears the memory; the trident never touches it.
#[test]
fn player_projectiles_record_last_victim() {
    let Some((mut p, dir)) = open("victim") else { return };
    let z1 = mob(&mut p, Kind::Zombie, [3.5, -60.0, 0.5], 20.0);
    let z2 = mob(&mut p, Kind::Zombie, [6.5, -60.0, 0.5], 20.0);
    let z3 = mob(&mut p, Kind::Zombie, [9.5, -60.0, 0.5], 20.0);

    let mut arrow = Proj::new(PKind::Arrow, 900_101, [2.5, -59.0, 0.5], stack("minecraft:arrow"));
    arrow.owner = Some(p.s.uuid);
    arrow.damage = 2.0;
    arrow.vel = [1.0, 0.0, 0.0];
    p.s.mobs.player_ticks = 77;
    let pos = p.s.mob_ref(z1).expect("zombie").pos();
    p.s.proj_hit_entity(&mut arrow, living(z1, pos));
    assert_eq!(p.s.mobs.player_hit, Some((Ent::Mob(z1), 77)), "player's arrow");

    let mut wind = Proj::new(PKind::WindCharge, 900_102, [5.5, -59.0, 0.5], stack("minecraft:wind_charge"));
    wind.owner = Some(p.s.uuid);
    wind.vel = [1.0, 0.0, 0.0];
    p.s.mobs.player_ticks = 90;
    let pos = p.s.mob_ref(z2).expect("zombie").pos();
    p.s.proj_hit(&mut wind, Hit::Entity(living(z2, pos)));
    assert_eq!(p.s.mobs.player_hit, Some((Ent::Mob(z2), 90)), "player's wind charge");

    // Minecart: non-living target, memory cleared.
    let cart = crate::minecart::Cart::new(crate::minecart::CKind::Rideable, 900_103, [12.5, -60.0, 0.5]);
    p.s.cart_add(cart);
    let mut arrow2 = Proj::new(PKind::Arrow, 900_104, [11.5, -59.5, 0.5], stack("minecraft:arrow"));
    arrow2.owner = Some(p.s.uuid);
    arrow2.damage = 2.0;
    arrow2.vel = [1.0, 0.0, 0.0];
    p.s.proj_hit_entity(&mut arrow2, EntityHit { ent: Target::Cart(900_103), loc: [12.5, -59.5, 0.5] });
    assert_eq!(p.s.mobs.player_hit, None, "arrow on a minecart");

    // A victim already recorded: the trident neither replaces nor clears it.
    p.s.mobs.player_hit = Some((Ent::Mob(z1), 95));
    p.s.mobs.player_ticks = 100;
    let mut trident = Proj::new(PKind::Trident, 900_105, [8.5, -59.0, 0.5], stack("minecraft:trident"));
    trident.owner = Some(p.s.uuid);
    trident.vel = [1.0, 0.0, 0.0];
    let pos = p.s.mob_ref(z3).expect("zombie").pos();
    p.s.proj_hit_entity(&mut trident, living(z3, pos));
    assert!(p.s.mob_ref(z3).expect("zombie").health < 20.0, "the trident hurt");
    assert_eq!(p.s.mobs.player_hit, Some((Ent::Mob(z1), 95)), "the trident does not set the last victim");
    finish(p, dir);
}

/// Flaming arrow and trident on an enderman (who dodges): no bounce, the projectile
/// keeps its speed and the enderman keeps the fire set by the arrow.
#[test]
fn projectiles_pass_dodging_enderman() {
    let Some((mut p, dir)) = open("ender") else { return };
    let e = mob(&mut p, Kind::Enderman, [3.5, -60.0, 0.5], 40.0);
    let mut arrow = Proj::new(PKind::Arrow, 900_201, [2.5, -58.5, 0.5], stack("minecraft:arrow"));
    arrow.owner = Some(p.s.uuid);
    arrow.damage = 2.0;
    arrow.vel = [2.0, 0.0, 0.0];
    arrow.fire = 100;
    let pos = p.s.mob_ref(e).expect("enderman").pos();
    p.s.proj_hit_entity(&mut arrow, living(e, pos));
    let m = p.s.mob_ref(e).expect("enderman");
    assert_eq!(m.health, 40.0, "enderman unharmed");
    assert_eq!(m.fire, 100, "the arrow's fire stays");
    assert_eq!(arrow.vel, [2.0, 0.0, 0.0], "arrow neither sent back nor slowed");
    assert!(!arrow.removed, "the arrow continues");

    let e2 = mob(&mut p, Kind::Enderman, [-3.5, -60.0, 0.5], 40.0);
    let mut trident = Proj::new(PKind::Trident, 900_202, [-2.5, -58.5, 0.5], stack("minecraft:trident"));
    trident.owner = Some(p.s.uuid);
    trident.vel = [-2.0, 0.0, 0.0];
    let yaw = trident.yaw;
    let pos = p.s.mob_ref(e2).expect("enderman").pos();
    p.s.proj_hit_entity(&mut trident, living(e2, pos));
    assert_eq!(p.s.mob_ref(e2).expect("enderman").health, 40.0, "enderman unharmed");
    assert_eq!(trident.vel, [-2.0, 0.0, 0.0], "trident neither sent back nor slowed");
    assert_eq!(trident.yaw, yaw, "no U-turn");
    finish(p, dir);
}

/// Damage potion thrown on an enderman: no damage, teleport; water potion: 1 damage
/// then teleport.
#[test]
fn thrown_potions_on_enderman() {
    let Some((mut p, dir)) = open("enpot") else { return };
    let start = [0.5, -60.0, 10.5];
    let e = mob(&mut p, Kind::Enderman, start, 40.0);
    let mut harm = Proj::new(PKind::SplashPotion, 900_301, [0.5, -59.5, 10.5], potion("minecraft:splash_potion", "minecraft:harming"));
    p.s.proj_hit(&mut harm, ground([0.5, -59.5, 10.5]));
    let m = p.s.mob_ref(e).expect("enderman");
    assert_eq!(m.health, 40.0, "the damage potion does not hurt the enderman");
    assert_ne!(m.pos(), start, "the enderman teleported");

    let start2 = [0.5, -60.0, -10.5];
    let e2 = mob(&mut p, Kind::Enderman, start2, 40.0);
    let mut water = Proj::new(PKind::SplashPotion, 900_302, [0.5, -59.5, -10.5], potion("minecraft:splash_potion", "minecraft:water"));
    p.s.proj_hit(&mut water, ground([0.5, -59.5, -10.5]));
    let m = p.s.mob_ref(e2).expect("enderman");
    assert_eq!(m.health, 39.0, "water hurts the enderman");
    assert_ne!(m.pos(), start2, "then it teleports");
    finish(p, dir);
}

/// Water potion: every axolotl whose box touches the area (even beyond 4 blocks) gains
/// 1,800 air, without exceeding 6,000.
#[test]
fn water_potion_rehydrates_axolotls() {
    let Some((mut p, dir)) = open("axo") else { return };
    let a1 = mob(&mut p, Kind::Axolotl, [10.5, -60.0, 14.8], 14.0);
    let a2 = mob(&mut p, Kind::Axolotl, [11.5, -60.0, 10.5], 14.0);
    p.s.mobs.get_mut(a1).expect("axolotl").air = 100;
    p.s.mobs.get_mut(a2).expect("axolotl").air = 5000;
    let mut water = Proj::new(PKind::SplashPotion, 900_401, [10.5, -60.0, 10.5], potion("minecraft:splash_potion", "minecraft:water"));
    p.s.proj_hit(&mut water, ground([10.5, -60.0, 10.5]));
    assert_eq!(p.s.mob_ref(a1).expect("axolotl").air, 1900, "at 4.3 blocks: rehydrated");
    assert_eq!(p.s.mob_ref(a2).expect("axolotl").air, 6000, "cap of 6,000");
    finish(p, dir);
}

/// Rocket that dives against the face of a honey block: it slides (vertical speed set,
/// horizontal slowed) before the rest of its flight.
#[test]
fn firework_slides_on_honey() {
    let Some((mut p, dir)) = open("honey") else { return };
    p.run("setblock 20 -60 20 minecraft:honey_block\n");
    let mut fw = Proj::new(PKind::Firework, 900_501, [19.87, -59.5, 20.5], stack("minecraft:firework_rocket"));
    fw.vel = [0.1, -0.5, 0.0];
    let hit = Hit::Block(BlockHit { loc: [19.875, -59.5, 20.5], pos: [20, -60, 20], face: 4, inside: false, border: false });
    p.s.proj_hit(&mut fw, hit);
    let old = -0.5 / f64::from(0.98f32) + 0.08;
    let expect = [0.1 * (-0.05 / old), (-0.05 - 0.08) * f64::from(0.98f32), 0.0];
    assert_eq!(fw.vel, expect, "honey slide");
    assert!(!fw.removed, "without an explosion, the rocket continues");
    finish(p, dir);
}

/// Shulker bullet touching a large fireball: the ball leaves according to the bullet's momentum
/// (known speed normalised), not according to the shooter's look; zero momentum on the first tick.
#[test]
fn shulker_bullet_redirects_by_momentum() {
    let Some((mut p, dir)) = open("bullet") else { return };
    p.s.yaw = -90.0; // player turned towards +x
    p.s.pitch = 0.0;
    for (n, (known, expect)) in [([0.0, 0.0, 0.3], [0.0, 0.0, 1.0]), ([0.0; 3], [0.0; 3])].into_iter().enumerate() {
        let fid = 900_601 + n as i32 * 10;
        let mut fb = Proj::new(PKind::LargeFireball, fid, [30.5, -55.0, 30.5], stack("minecraft:fire_charge"));
        fb.vel = [0.0, -0.1, 0.0];
        p.s.proj_add(fb);
        let mut b = Proj::new(PKind::ShulkerBullet, fid + 1, [30.5, -55.0, 29.5], stack("minecraft:air"));
        b.owner = Some(p.s.uuid);
        b.bullet = Some(Box::new(BulletState { known_speed: known, ..Default::default() }));
        p.s.proj_hit(&mut b, Hit::Entity(EntityHit { ent: Target::Proj(fid), loc: [30.5, -55.0, 30.3] }));
        let q = p.s.proj.list.iter().find(|q| q.id == fid).expect("fireball");
        assert_eq!(q.vel, expect, "momentum {known:?}");
        assert_eq!(q.owner, Some(p.s.uuid), "the bullet gives its author");
    }
    finish(p, dir);
}

/// The known speed of the bullet is its movement between the last two tick starts.
#[test]
fn shulker_bullet_known_speed_tracks_ticks() {
    let Some((mut p, dir)) = open("bspeed") else { return };
    let mut b = Proj::new(PKind::ShulkerBullet, 900_701, [-30.5, -50.0, -30.5], stack("minecraft:air"));
    b.bullet = Some(Box::new(BulletState::default()));
    b.kept.update(|k| k.no_gravity = true);
    b.vel = [0.0, 0.0, 0.25];
    p.s.shulker_bullet_tick(&mut b);
    assert_eq!(b.bullet.as_ref().expect("state").known_speed, [0.0; 3], "first tick: zero");
    let before = b.pos;
    p.s.shulker_bullet_tick(&mut b);
    let after_first = b.bullet.as_ref().expect("state").known_speed;
    let start = [-30.5, -50.0, -30.5];
    assert_eq!(after_first, [before[0] - start[0], before[1] - start[1], before[2] - start[2]], "movement of tick 1");
    finish(p, dir);
}

/// Arrow, wind charge and sword hit of the player on a dragon part: the part is not a living being,
/// the player's last victim is cleared (wolves do not target the dragon).
#[test]
fn dragon_part_hits_clear_last_victim() {
    let Some((mut p, dir)) = open("dragonpart") else { return };
    let z = mob(&mut p, Kind::Zombie, [-6.5, -60.0, 0.5], 20.0);
    let mut d = p.s.new_mob(Kind::EnderDragon, [0.5, -50.0, 8.5], 0.0);
    d.persistent = true;
    let part = [0.5, -60.0, 2.5];
    d.end.dragon.as_mut().expect("dragon").parts = [part; 8];
    let id = d.id;
    p.s.add_mob(d);
    let hit = EntityHit { ent: Target::Part(id, 0), loc: [0.5, -59.5, 2.5] };

    p.s.mobs.player_hit = Some((Ent::Mob(z), 1));
    let mut arrow = Proj::new(PKind::Arrow, 900_801, [0.5, -59.5, 1.5], stack("minecraft:arrow"));
    arrow.owner = Some(p.s.uuid);
    arrow.damage = 2.0;
    arrow.vel = [0.0, 0.0, 1.0];
    p.s.proj_hit_entity(&mut arrow, hit);
    assert_eq!(p.s.mobs.player_hit, None, "arrow on a dragon part");

    p.s.mobs.player_hit = Some((Ent::Mob(z), 2));
    let mut wind = Proj::new(PKind::WindCharge, 900_802, [0.5, -59.5, 1.5], stack("minecraft:wind_charge"));
    wind.owner = Some(p.s.uuid);
    wind.vel = [0.0, 0.0, 1.0];
    p.s.proj_hit(&mut wind, Hit::Entity(hit));
    assert_eq!(p.s.mobs.player_hit, None, "wind charge on a dragon part");

    p.s.mobs.player_hit = Some((Ent::Mob(z), 3));
    p.s.mobs.attack_ticker = 100;
    // Out of the invulnerability window of the arrow's hit: the sword's hit lands on its own.
    p.s.mobs.get_mut(id).expect("dragon").damage_cooldown = 0;
    let health_before = p.s.mob_ref(id).expect("dragon").health;
    let dealt_before = p.s.stat_value("minecraft:custom", "minecraft:damage_dealt");
    assert!(p.s.dragon_part_attacked(id + 1), "hit on the head handled");
    assert!(p.s.mob_ref(id).expect("dragon").health < health_before, "the hit landed");
    assert_eq!(p.s.mobs.player_hit, None, "player's hit on a dragon part");
    // Not a living target: no damage statistic (the game counts it on living targets only).
    assert_eq!(p.s.stat_value("minecraft:custom", "minecraft:damage_dealt"), dealt_before, "damage counted on a part");
    finish(p, dir);
}

/// Damage without an author on an enderman: the 1-in-10 draw is always consumed, then the three
/// draws of the destination; as a passenger, it stays in its vehicle; dead, nothing more.
#[test]
fn enderman_unattributed_hurt_draws() {
    use crate::mobs::jrand::JRand;
    // Generator steps consumed between two states (a 1-in-10 or 1-in-64 draw = 1 step, a
    // double = 2 steps).
    fn steps(start: JRand, after: JRand) -> usize {
        let mut r = start;
        (0..500)
            .find(|_| {
                let (mut a, mut b) = (r, after);
                let same = (0..4).all(|_| a.next_int() == b.next_int());
                r.next_int();
                same
            })
            .expect("steps not found")
    }
    let Some((mut p, dir)) = open("enrng") else { return };
    let mut counts = std::collections::BTreeSet::new();
    for seed in 0..40 {
        let mut m = p.s.new_mob(Kind::Enderman, [0.5, -60.0, 5.5], 0.0);
        m.mount.vehicle = Some(999_999);
        m.rng = JRand::new(seed);
        let start = m.pos();
        p.s.mob_hurt(&mut m, "minecraft:drown", 1.0, None, None);
        assert_eq!(m.pos(), start, "passenger: no teleport (seed {seed})");
        counts.insert(steps(JRand::new(seed), m.rng));
    }
    // 1-in-10 draw at zero: nothing more; otherwise the three draws of the destination (5 steps).
    let v: Vec<usize> = counts.into_iter().collect();
    assert!(v.len() == 2 && v[1] - v[0] == 5, "steps consumed per seed: {v:?}");

    // Dead: the 1-in-10 draw stays consumed (one more step than with a living author).
    let mut dead = |by: Option<Ent>| {
        let mut m = p.s.new_mob(Kind::Enderman, [0.5, -60.0, -5.5], 0.0);
        m.health = 1.0;
        m.rng = JRand::new(7);
        p.s.mob_hurt(&mut m, "minecraft:drown", 10.0, by, None);
        assert!(!m.alive(), "enderman killed");
        steps(JRand::new(7), m.rng)
    };
    let (none, player) = (dead(None), dead(Some(Ent::Player)));
    assert_eq!(none, player + 1, "death without author: only the 1-in-10 draw more");
    finish(p, dir);
}

/// The bobber's flight meets a minecart: it hooks it (the game's bobber takes every entity a
/// projectile can hit, dropped items besides).
#[test]
fn bobber_hooks_minecart() {
    let Some((mut p, dir)) = open("hookcart") else { return };
    p.s.cart_add(crate::minecart::Cart::new(crate::minecart::CKind::Rideable, 900_901, [14.5, -60.0, 14.5]));
    cast(&mut p);
    let h = p.s.own_hook_mut().expect("bobber");
    h.p.pos = [12.5, -59.7, 14.5];
    h.p.vel = [2.0, 0.0, 0.0];
    p.s.own_hook_tick();
    let h = p.s.own_hook().expect("bobber kept");
    assert!(matches!(h.hooked, Some(Target::Cart(900_901))), "hooked: {:?}", h.hooked);
    finish(p, dir);
}

/// A boat at `pos` with the host aboard (`host`), or empty.
fn boat(p: &mut Probe, id: i32, pos: [f64; 3], host: bool) {
    let kind = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    p.s.cart_add(crate::minecart::Cart::new(crate::minecart::CKind::Boat(kind), id, pos));
    if host {
        let (i, mut c) = p.s.cart_take(id).expect("boat");
        assert!(p.s.player_start_riding_cart(&mut c), "the host boards");
        p.s.cart_put(i, c);
    }
}

/// Cast downwards from a boat, the bobber does not hook that boat (it comes to rest on it), like
/// the game where a projectile that has not left its owner cannot hit what shares the owner's
/// vehicle; it still hooks another boat. Before: it hooked the boat its owner sat in.
#[test]
fn bobber_ignores_the_boat_its_owner_sits_in() {
    let Some((mut p, dir)) = open("hookownboat") else { return };
    boat(&mut p, 900_910, [0.5, -60.0, 0.5], true);
    p.s.pitch = 80.0;
    cast(&mut p);
    let mut stranger = p.s.own_hook().expect("bobber").p.clone();
    stranger.left_owner = true;
    let own_boat = |h: &Hit| matches!(h, Hit::Entity(e) if matches!(e.ent, Target::Cart(900_910)));
    assert!(own_boat(&p.s.hit_on_move(&stranger, true)), "setup: the boat is not on the bobber's way");
    for _ in 0..10 {
        p.s.own_hook_tick();
        let h = p.s.own_hook().expect("bobber kept");
        assert!(h.hooked.is_none(), "hooked: {:?}", h.hooked);
    }
    boat(&mut p, 900_911, [2.6, -60.0, 0.5], false);
    let h = p.s.own_hook_mut().expect("bobber");
    h.state = HookState::Flying;
    h.p.pos = [1.5, -59.7, 0.5];
    h.p.vel = [1.0, 0.0, 0.0];
    h.p.left_owner = false;
    p.s.own_hook_tick();
    let h = p.s.own_hook().expect("bobber kept");
    assert!(!h.p.left_owner, "setup: still within its owner's reach");
    assert!(matches!(h.hooked, Some(Target::Cart(900_911))), "hooked: {:?}", h.hooked);
    finish(p, dir);
}

/// An arrow shot down from a vehicle passes through the vehicle and its other riders until it has
/// left them all (boat with a cow aboard, then a mount); it hits them once it has.
#[test]
fn arrow_ignores_its_owners_vehicle_and_riders() {
    let Some((mut p, dir)) = open("ownvehicle") else { return };
    boat(&mut p, 900_920, [0.5, -60.0, 0.5], true);
    let cow = mob(&mut p, Kind::Cow, [0.5, -60.0, 0.9], 10.0);
    p.s.mobs.get_mut(cow).expect("cow").mount.vehicle = Some(900_920);
    p.s.cart_mut(900_920).expect("boat").passengers.push(crate::mobs::mob::Passenger::Mob(cow));
    let mut arrow = Proj::new(PKind::Arrow, 900_921, [0.5, -58.0, 0.9], stack("minecraft:arrow"));
    arrow.owner = Some(p.s.uuid);
    arrow.vel = [0.0, -1.9, 0.0];
    let met = |p: &Probe, a: &Proj| match p.s.hit_on_move(a, false) {
        Hit::Entity(e) => Some(e.ent),
        _ => None,
    };
    assert!(met(&p, &arrow).is_none(), "its owner's boat: {:?}", met(&p, &arrow));
    arrow.left_owner = true;
    assert!(met(&p, &arrow).is_some(), "hits them once it left");
    // Out of the player's reach, still in the wider boat's.
    let mut near = Proj::new(PKind::Arrow, 900_922, [2.2, -59.9, 0.5], stack("minecraft:arrow"));
    near.owner = Some(p.s.uuid);
    p.s.check_left_owner(&mut near);
    assert!(!near.left_owner, "still by its owner's boat");
    p.s.player_stop_riding_cart();
    p.s.pos = [0.5, -60.0, 0.5];
    p.s.check_left_owner(&mut near);
    assert!(near.left_owner, "its owner on foot is out of reach");

    let horse = mob(&mut p, Kind::Horse, [8.5, -60.0, 8.5], 20.0);
    let rider = p.s.player_passenger();
    p.s.mobs.get_mut(horse).expect("horse").mount.passengers.push(rider);
    p.s.mobs.mounts.riding.vehicle = Some(horse);
    p.s.pos = [8.5, -59.0, 8.5];
    arrow.pos = [8.5, -58.0, 8.5];
    arrow.left_owner = false;
    assert!(met(&p, &arrow).is_none(), "its owner's mount: {:?}", met(&p, &arrow));
    arrow.left_owner = true;
    assert!(met(&p, &arrow).is_some(), "hits the mount once it left");
    finish(p, dir);
}

/// A hooked guest who goes to another dimension is let go, like an entity the game finds in
/// another world than the bobber's.
#[test]
fn hooked_guest_in_another_dimension_is_let_go() {
    let Some((mut p, dir)) = open("hookguest") else { return };
    let (gid, _keep) = guest(&mut p, "Guest", [3.5, -60.0, 0.5]);
    cast(&mut p);
    let h = p.s.own_hook_mut().expect("bobber");
    h.state = HookState::Hooked;
    h.hooked = Some(Target::OtherPlayer(gid));
    p.s.own_hook_tick();
    let h = p.s.own_hook().expect("bobber kept");
    assert!(matches!(h.hooked, Some(Target::OtherPlayer(id)) if id == gid), "guest here: still hooked");
    assert_eq!((h.p.pos[0], h.p.pos[2]), (3.5, 0.5), "the bobber follows the guest");
    guest_ctx(&mut p, "Guest").client_world = "minecraft:the_nether".into();
    p.s.own_hook_tick();
    let h = p.s.own_hook().expect("bobber kept");
    assert!(h.hooked.is_none() && h.state == HookState::Flying, "guest in the Nether: let go");
    finish(p, dir);
}

const HOOKED_PLAYER_PACK: &[(&str, &str)] = &[
    ("pack.mcmeta", PACK_FORMAT),
    (
        "data/t/advancement/hooked_player.json",
        r#"{"criteria":{"c":{"trigger":"minecraft:fishing_rod_hooked","conditions":{"entity":{"type":"minecraft:entity_properties","entity":"this","predicate":{"type":"minecraft:player"}}}}}}"#,
    ),
];

/// Reeling in a hooked guest: `fishing_rod_hooked` sees the guest, a player.
#[test]
fn reeled_guest_meets_player_condition() {
    let Some((mut p, dir)) = open_with_pack("hookedplayer", HOOKED_PLAYER_PACK) else { return };
    let a = adv(&p, "t:hooked_player");
    let (gid, _keep) = guest(&mut p, "Guest", [3.5, -60.0, 0.5]);
    cast(&mut p);
    let h = p.s.own_hook_mut().expect("bobber");
    h.state = HookState::Hooked;
    h.hooked = Some(Target::OtherPlayer(gid));
    assert!(p.s.fishing_rod_use(0), "reeled in");
    assert!(p.s.own_hook().is_none(), "bobber gone");
    assert!(p.s.prog.done(a), "the hooked guest is a player");
    finish(p, dir);
}

const AWAY_PACK: &[(&str, &str)] = &[
    ("pack.mcmeta", PACK_FORMAT),
    ("data/t/function/away.mcfunction", "execute in minecraft:the_nether run tp @s 0.5 80 0.5\n"),
    (
        "data/t/advancement/away.json",
        r#"{"criteria":{"c":{"trigger":"minecraft:fishing_rod_hooked"}},"rewards":{"function":"t:away"}}"#,
    ),
];

/// A fish caught whose criterion's reward takes the player to the Nether: the catch is still
/// thrown in the bobber's world, at the bobber.
#[test]
fn catch_lands_in_bobber_world_when_reward_moves_player() {
    let Some((mut p, dir)) = open_with_pack("catchaway", AWAY_PACK) else { return };
    cast(&mut p);
    let at = [6.5, -60.0, 6.5];
    let h = p.s.own_hook_mut().expect("bobber");
    h.p.pos = at;
    h.nibble = 10;
    assert!(p.s.fishing_rod_use(0), "reeled in");
    assert_eq!(p.s.dim.name, "minecraft:the_nether", "the reward took the player away");
    let near = |d: &crate::drops::ItemEnt| (d.pos[0] - at[0]).abs() < 1e-6 && (d.pos[2] - at[2]).abs() < 1e-6;
    assert!(!p.s.life.drops.iter().any(near), "a catch thrown in the Nether");
    let caught = p.s.in_world("minecraft:overworld", |s| s.life.drops.iter().filter(|d| near(d)).count());
    assert!(caught >= 1, "no catch where the bobber was");
    finish(p, dir);
}

const BOTH_PACK: &[(&str, &str)] = &[
    ("pack.mcmeta", PACK_FORMAT),
    (
        "data/t/advancement/both.json",
        r#"{"criteria":{"c":{"trigger":"minecraft:killed_by_arrow","conditions":{"victims":[{"type":"minecraft:entity_properties","entity":"this","predicate":{"type":"minecraft:player"}},{"type":"minecraft:entity_properties","entity":"this","predicate":{"type":"minecraft:zombie"}}]}}}}"#,
    ),
];

/// A piercing arrow kills a guest, then a zombie: the guest stays among the arrow's victims, the
/// second hit reports both.
#[test]
fn piercing_arrow_keeps_killed_guest() {
    let Some((mut p, dir)) = open_with_pack("pierceguest", BOTH_PACK) else { return };
    let a = adv(&p, "t:both");
    let (gid, _keep) = guest(&mut p, "Guest", [3.5, -60.0, 0.5]);
    guest_ctx(&mut p, "Guest").vit.health = 0.5;
    let z = mob(&mut p, Kind::Zombie, [6.5, -60.0, 0.5], 0.5);
    let mut arrow = Proj::new(PKind::Arrow, 900_951, [2.5, -59.0, 0.5], stack("minecraft:arrow"));
    arrow.owner = Some(p.s.uuid);
    arrow.pierce = 2;
    arrow.damage = 2.0;
    arrow.vel = [3.0, 0.0, 0.0];
    p.s.proj_hit_entity(&mut arrow, EntityHit { ent: Target::OtherPlayer(gid), loc: [3.5, -59.0, 0.5] });
    assert!(guest_ctx(&mut p, "Guest").vit.dead, "guest killed");
    assert!(!p.s.prog.done(a), "the guest alone");
    let pos = p.s.mob_ref(z).expect("zombie").pos();
    p.s.proj_hit_entity(&mut arrow, living(z, pos));
    assert!(!p.s.ent_alive(Ent::Mob(z)), "zombie killed");
    assert!(p.s.prog.done(a), "guest and zombie killed by the same arrow");
    finish(p, dir);
}

/// Rotation interpolation: the game's turn-by-turn result for ordinary angles; an angle so large
/// that a turn no longer changes it ends instead of looping (anti-hang guard: 120 s).
#[test]
fn lerp_rotation_ends_for_huge_angles() {
    fn game(old: f32, new: f32) -> f32 {
        let mut o = old;
        while new - o < -180.0 {
            o -= 360.0;
        }
        while new - o >= 180.0 {
            o += 360.0;
        }
        o + 0.2 * (new - o)
    }
    let cases = [(170.0, -170.0), (-170.0, 170.0), (0.0, 180.0), (0.0, -180.0), (720.5, 10.0), (-1000.0, 3.0)];
    for (old, new) in cases.into_iter().chain([(179.9, -179.9), (5.0e6, 1.0), (-3.0e7, -2.0)]) {
        assert_eq!(super::lerp_rotation(old, new).to_bits(), game(old, new).to_bits(), "{old} -> {new}");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send((super::lerp_rotation(1.0e12, 0.0), super::lerp_rotation(-3.0e38, 10.0)));
    });
    let (a, b) = rx.recv_timeout(std::time::Duration::from_secs(120)).expect("anti-hang guard: no end in 120 s");
    assert!(a.is_finite() && b.is_finite(), "{a} {b}");
}

/// A pearl flying over loaded chunks: the chunk loading around it builds no list.
#[test]
fn pearl_over_loaded_chunks_allocates_nothing() {
    if cfg!(feature = "memstats") {
        return; // the bench allocator replaces the per-thread counter
    }
    let Some((mut p, dir)) = open("pearlalloc") else { return };
    let mut pearl = Proj::new(PKind::EnderPearl, p.s.proj_new_id(), [0.5, -50.0, 0.5], stack("minecraft:ender_pearl"));
    pearl.owner = Some(p.s.uuid);
    p.s.proj.list.push(pearl);
    p.s.load_pearl_chunks();
    let allocs = crate::test_alloc::allocations();
    p.s.load_pearl_chunks();
    assert_eq!(crate::test_alloc::allocations() - allocs, 0, "allocated with every chunk loaded");
    finish(p, dir);
}
