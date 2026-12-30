//! Unit tests of family F13 (info sheets, brains, ordering of behaviors).

use super::super::brainy::brain::Act;
use super::super::species::{Kind, dims};
use super::*;

#[test]
fn info_sheets_match_the_game() {
    let p = info(Kind::Piglin);
    assert_eq!((p.width, p.height, p.eye), (0.6, 1.95, 1.79));
    assert_eq!(p.health, 16.0);
    assert_eq!(p.attack, 5.0);
    assert!(!p.not_in_peaceful, "the piglin stays in peaceful");
    let b = info(Kind::PiglinBrute);
    assert_eq!((b.health, b.attack, b.follow, b.xp), (50.0, 7.0, 12.0, 20));
    let z = info(Kind::ZombifiedPiglin);
    assert!(z.fire_immune && !z.burns);
    assert_eq!((z.follow, z.armor, z.attack), (35.0, 2.0, 5.0));
    let h = info(Kind::Hoglin);
    assert_eq!((h.width, h.height), (1.396_484_4, 1.4));
    assert_eq!(h.ambient_interval, 120);
    assert!(info(Kind::Zoglin).fire_immune);
    assert_eq!(dims(Kind::Piglin, true), (0.49, 0.98, 0.78));
    assert_eq!(dims(Kind::Hoglin, true), (0.75, 0.85, 0.625));
}

#[test]
fn species_names_resolve() {
    for (n, k) in [
        ("minecraft:piglin", Kind::Piglin),
        ("minecraft:piglin_brute", Kind::PiglinBrute),
        ("minecraft:zombified_piglin", Kind::ZombifiedPiglin),
        ("minecraft:hoglin", Kind::Hoglin),
        ("minecraft:zoglin", Kind::Zoglin),
    ] {
        assert_eq!(Kind::from_name(n), Some(k));
    }
    assert!(Kind::ZombifiedPiglin.zombie_like() && Kind::ZombifiedPiglin.undead());
    assert!(!Kind::Zoglin.zombie_like() && Kind::Zoglin.undead());
    assert!(Kind::Hoglin.is_animal() && Kind::Hoglin.is_monster() && Kind::Hoglin.ageable());
}

#[test]
fn piglin_brain_orders_core_then_activities() {
    let mut rng = test_rng();
    let b = brain::piglin(&mut rng);
    // Core: 9 behaviors at priorities 0 to 8.
    let core: Vec<i32> = b.nodes.iter().filter(|n| n.act == Act::Core).map(|n| n.prio).collect();
    assert_eq!(core, (0..9).collect::<Vec<_>>());
    // Idle: 8 behaviors from 10.
    assert_eq!(b.nodes.iter().filter(|n| n.act == Act::Idle).count(), 8);
    // Sensors: initial delays drawn from the entity random (0 to 19).
    assert_eq!(b.sensors.len(), 5);
    assert!(b.sensors.iter().all(|s| (0..20).contains(&s.1)));
    assert_eq!(b.act, Act::Idle);
}

#[test]
fn brains_of_the_family() {
    let mut rng = test_rng();
    assert_eq!(brain::brute(&mut rng).sensors.len(), 5);
    assert_eq!(brain::hoglin(&mut rng).sensors.len(), 4);
    assert_eq!(brain::zoglin(&mut rng).sensors.len(), 2);
}

#[test]
fn hoglin_age_boundary() {
    let mut m = Mob::new(Kind::Hoglin, 1, 1, [0.0; 3], 0.0, test_rng());
    on_new(&mut m);
    m.age = -24000;
    age_boundary(&mut m);
    assert_eq!((m.attrs.attack.base, m.pig.xp_reward), (0.5, 3));
    m.age = 0;
    age_boundary(&mut m);
    assert_eq!((m.attrs.attack.base, m.pig.xp_reward), (6.0, 5));
    assert_eq!(m.attrs.knockback_resistance.base, f64::from(0.6f32));
}

#[test]
fn piglin_baby_speed_modifier() {
    let mut m = Mob::new(Kind::Piglin, 1, 1, [0.0; 3], 0.0, test_rng());
    on_new(&mut m);
    let base = m.movement_speed();
    set_piglin_baby(&mut m, true);
    assert!((m.movement_speed() - base * 1.2).abs() < 1e-6);
    set_piglin_baby(&mut m, false);
    assert!((m.movement_speed() - base).abs() < 1e-9);
    assert!(m.can_pickup, "piglins pick up by default");
}

#[test]
fn piglin_metadata_and_nbt_round_trip() {
    let mut m = Mob::new(Kind::Piglin, 1, 1, [0.0; 3], 0.0, test_rng());
    on_new(&mut m);
    m.define_data();
    m.pig.immune = true;
    m.pig.dancing = true;
    set_piglin_baby(&mut m, true);
    m.pig.inventory.push(Some(crate::player::Stack { id: "minecraft:gold_nugget".into(), count: 5, components: None }));
    if let Some(b) = m.bm.brain.as_mut() {
        b.mem.pig.hunted_recently.set_exp(true, 1234);
        b.mem.pig.angry_at.set_exp(42, 600);
    }
    m.sync_data();
    assert_eq!(m.get(16), Some(&rc_packets::entity::Meta::Bool(true)));
    assert_eq!(m.get(17), Some(&rc_packets::entity::Meta::Bool(true)));
    assert_eq!(m.get(19), Some(&rc_packets::entity::Meta::Bool(true)));
    let e = m.save();
    let mut n = Mob::new(Kind::Piglin, 2, 2, [0.0; 3], 0.0, test_rng());
    on_new(&mut n);
    n.load(&e);
    assert!(n.baby && n.pig.immune);
    let inv: Vec<(&str, i32)> = n.pig.inventory.iter().flatten().map(|s| (s.id.as_str(), s.count)).collect();
    assert_eq!(inv, [("minecraft:gold_nugget", 5)]);
    let b = n.bm.brain.as_ref().expect("brain");
    assert_eq!(b.mem.pig.hunted_recently.ttl, 1234);
    assert_eq!((b.mem.pig.angry_at.get(), b.mem.pig.angry_at.ttl), (Some(42), 600));
}

/// A permanent modifier of the hoglin's attack damage survives the save (before: the base
/// written for the hoglin replaced the whole entry, modifiers dropped).
#[test]
fn hoglin_attack_damage_modifier_survives_the_save() {
    let mut h = Mob::new(Kind::Hoglin, 1, 1, [0.0; 3], 0.0, test_rng());
    on_new(&mut h);
    h.attrs.attack.set_perm_mod("minecraft:test_bonus", 2.0, 0);
    let value = h.attrs.attack.value();
    let e = h.save();
    let entries = crate::nbtio::list(e.get("attributes"))
        .iter()
        .filter(|a| a.get("id").and_then(Nbt::as_str) == Some("minecraft:attack_damage"))
        .count();
    assert_eq!(entries, 1, "one attack damage entry");
    let mut n = Mob::new(Kind::Hoglin, 2, 2, [0.0; 3], 0.0, test_rng());
    on_new(&mut n);
    n.load(&e);
    assert_eq!((n.attrs.attack.base, n.attrs.attack.value()), (h.attrs.attack.base, value));
    assert!(n.attrs.attack.perm.contains(&"minecraft:test_bonus"), "modifier not read back");
}

// ---------- In a fresh flat world (26.3 data cache and client jar required) ----------

use super::super::jrand::JRand;
use crate::blocks::probe::Probe;
use crate::other_dimension_send_tests::{new_world, run};

fn spawn(p: &mut Probe, k: Kind, pos: [f64; 3]) -> i32 {
    let mut m = p.s.new_mob(k, pos, 0.0);
    m.head_yaw = 0.0;
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn health(p: &Probe, id: i32) -> f32 {
    p.s.mob_ref(id).expect("mob").health
}

fn spear_stack(components: Option<Nbt>) -> Option<Stack> {
    Some(Stack { id: "minecraft:iron_spear".into(), count: 1, components })
}

/// The hoglin's throw turns the push toward the target by its drawn angle, in radians: pushed
/// along +x, the horizontal push points at that angle.
#[test]
fn hoglin_throw_turns_the_push_by_radians() {
    let (mut p, _dir) = new_world("pig-throw");
    let hoglin = p.s.new_mob(Kind::Hoglin, [0.5, -60.0, 0.5], 0.0);
    let target = spawn(&mut p, Kind::Zombie, [3.5, -60.0, 0.5]);
    p.s.mobs.rng = JRand::new(5);
    let mut draws = p.s.mobs.rng;
    let angle = f64::from(draws.next_int_bound(21) - 10);
    assert_ne!(angle, 0.0, "setup: the seed must draw a turn");
    let before = p.s.mob_ref(target).expect("target").vel;
    p.s.hoglin_throw(&hoglin, Ent::Mob(target));
    let after = p.s.mob_ref(target).expect("target").vel;
    let (hx, hz) = (after[0] - before[0], after[2] - before[2]);
    assert!(hx.hypot(hz) > 0.0, "no push");
    let off = ((-hz).atan2(hx) - angle).rem_euclid(std::f64::consts::TAU);
    assert!(off.min(std::f64::consts::TAU - off) < 1e-3, "push turned by {} instead of {angle}", (-hz).atan2(hx));
}

/// While its brain ticks (the brain out of the mob), the hoglin's walk value still sees the
/// repellent its sensor just found: −1 within 8 blocks of it (before: 0, the brain looked up on
/// the mob was absent).
#[test]
fn hoglin_walk_value_sees_the_repellent_during_its_brain_tick() {
    let (mut p, _dir) = new_world("pig-repellent");
    run(&mut p, "setblock 4 -60 0 minecraft:respawn_anchor");
    let mut m = p.s.new_mob(Kind::Hoglin, [0.5, -60.0, 0.5], 0.0);
    let mut b = m.bm.brain.take().expect("brain");
    // Every sensor runs within its first 20 ticks.
    for _ in 0..21 {
        p.s.bz_brain_tick(&mut m, &mut b);
    }
    assert_eq!(b.mem.pig.nearest_repellent.get(), Some([4, -60, 0]), "setup: anchor not sensed");
    assert_eq!(walk_target_value(&p.s, &m, [4, -60, 3]), Some(-1.0), "repellent ignored during the tick");
    m.bm.brain = Some(b);
    assert_eq!(walk_target_value(&p.s, &m, [4, -60, 3]), Some(-1.0));
    assert_eq!(walk_target_value(&p.s, &m, [20, -60, 20]), Some(0.0));
}

/// A hoglin fed a crimson fungus falls in love and becomes persistent, like any interaction that
/// uses the item (before: in love, still able to despawn).
#[test]
fn hoglin_fed_crimson_fungus_becomes_persistent() {
    let (mut p, _dir) = new_world("pig-feed");
    let id = spawn(&mut p, Kind::Hoglin, [2.5, -60.0, 0.5]);
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(Stack { id: "minecraft:crimson_fungus".into(), count: 2, components: None });
    assert!(p.s.player_interact(id, 0), "feeding refused");
    let h = p.s.mob_ref(id).expect("hoglin");
    assert!(h.in_love > 0, "not in love");
    assert!(h.persistent, "fed hoglin not persistent");
    assert_eq!(p.s.slots[slot].as_ref().map(|s| s.count), Some(1), "fungus not used");
}

/// The portal's player check counts the players of its own world: a guest near the portal while
/// the host is far, a spectator only near it and while it holds tickets, nobody from another
/// world (before: the installed player only, wherever it stood).
#[test]
fn portal_counts_the_players_of_its_world() {
    let (mut p, _dir) = new_world("pig-portal-players");
    let at = [8, -60, 8];
    p.s.pos = [208.5, -60.0, 8.5];
    assert!(!p.s.player_close_for_spawning(at), "setup: the host is 200 blocks away");
    let (_guest, _keep) = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [16.5, -60.0, 8.5]);
    assert!(p.s.player_close_for_spawning(at), "the guest 8 blocks away does not count");
    let set_guest_mode = |p: &mut Probe, mode: i32| {
        let ctx = p.s.lan.as_mut().and_then(|l| l.guests.last_mut()?.ctx.as_mut()).expect("guest");
        ctx.game_mode = mode;
    };
    set_guest_mode(&mut p, 3);
    assert!(p.s.player_close_for_spawning(at), "a spectator guest 8 blocks away does not count");
    run(&mut p, "gamerule minecraft:spectators_generate_chunks false");
    assert!(!p.s.player_close_for_spawning(at), "a spectator guest holding no ticket counts");
    set_guest_mode(&mut p, 0);
    p.s.pos = [8.5, -60.0, 8.5];
    assert!(p.s.player_close_for_spawning(at));
    let in_nether = p.s.in_world(crate::dims::NETHER, |s| s.player_close_for_spawning(at));
    assert!(!in_nether, "overworld players counted at their coordinates in the Nether");
    p.s.lan_close();
}

/// Ticks the mob keeps the spear of its main hand lowered.
fn spear_duration(p: &Probe, m: &Mob) -> i32 {
    super::spear::use_duration(&p.s.mob_kinetic(m, 0).expect("spear"))
}

/// A mob's spear reaches as far as its stack's `attack_range` says, times the mob factor: 8 × 0.5
/// reaches a zombie 3 blocks ahead, which the standard spear (1 to 2.25) misses.
#[test]
fn mob_spear_reach_follows_the_attack_range_component() {
    let (mut p, _dir) = new_world("pig-spear-range");
    p.s.pos = [20.5, -60.0, 20.5];
    let target = spawn(&mut p, Kind::Zombie, [0.5, -60.0, 3.5]);
    let mut m = p.s.new_mob(Kind::Piglin, [0.5, -60.0, 0.5], 0.0);
    m.head_yaw = 0.0;
    m.equipment[0] = spear_stack(None);
    assert_eq!(p.s.mob_weapon_reach(m.equipment[0].as_ref()), ((1.0, 2.25), 0.125), "standard spear reach");
    // One tick of use past the delay (well within the contact windows), moving 0.1 block per tick.
    let charge = |p: &mut Probe, m: &mut Mob| {
        m.use_ticks = spear_duration(p, m) - 200;
        m.pig.known_speed = [0.0, 0.0, 0.1];
        p.s.spear_use_tick(m);
    };
    let full = health(&p, target);
    charge(&mut p, &mut m);
    assert_eq!(health(&p, target), full, "the standard spear reached 3 blocks");
    let range = Nbt::Compound(vec![("max_reach".into(), Nbt::Float(8.0)), ("mob_factor".into(), Nbt::Float(0.5))]);
    m.equipment[0] = spear_stack(Some(Nbt::Compound(vec![("minecraft:attack_range".into(), range)])));
    assert_eq!(p.s.mob_weapon_reach(m.equipment[0].as_ref()), ((0.0, 4.0), f64::from(0.3f32)));
    charge(&mut p, &mut m);
    assert!(health(&p, target) < full, "the longer spear did not reach 3 blocks");
}

/// A zombie charging with a spear deals the contact damage (before: piglins and zombified
/// piglins only, the zombie, husk and zombie villager charged without touching).
#[test]
fn zombie_spear_charge_touches() {
    let (mut p, _dir) = new_world("pig-zombie-spear");
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    p.s.pos = [20.5, -60.0, 20.5];
    let target = spawn(&mut p, Kind::Zombie, [0.5, -60.0, 2.0]);
    let id = spawn(&mut p, Kind::Zombie, [0.5, -60.0, 0.5]);
    let i = p.s.mob_index(id).expect("zombie");
    let mut z = p.s.mobs.list.take(i).expect("zombie");
    z.equipment[0] = spear_stack(None);
    // Past the use delay (well within the contact windows), moving 0.1 block per tick toward the
    // target.
    p.s.mob_start_using(&mut z, 0);
    z.use_ticks = spear_duration(&p, &z) - 200;
    z.pig.last_known = Some([0.5, -60.0, 0.4]);
    let full = health(&p, target);
    p.s.tick_mob(&mut z);
    p.s.mobs.list.put(i, z);
    assert!(health(&p, target) < full, "the zombie's spear did not touch");
}

/// A rider's spear passes through its own mount and the player riding with it, and still hits the
/// target behind (before: the husk pushed its camel husk back at each charge taken at an angle).
#[test]
fn spear_charge_spares_the_riders_own_mount() {
    let (mut p, _dir) = new_world("pig-spear-mount");
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    p.s.pos = [20.5, -60.0, 20.5];
    p.s.game_mode = 0;
    let camel = spawn(&mut p, Kind::CamelHusk, [0.5, -60.0, 0.5]);
    let mut husk = p.s.new_mob(Kind::Husk, [0.5, -60.0, 0.5], 0.0);
    husk.equipment[0] = spear_stack(None);
    let i = p.s.mob_index(camel).expect("camel");
    let mut c = p.s.mobs.list.take(i).expect("camel");
    c.yaw = 45.0;
    assert!(p.s.mob_start_riding(&mut husk, &mut c, true), "setup: not mounted");
    p.s.mobs.list.put(i, c);
    // Heading diagonally, looking down at a target on the ground 1.6 blocks away.
    let at = 1.6 * std::f64::consts::FRAC_1_SQRT_2;
    let feet = husk.pos();
    let target = spawn(&mut p, Kind::Husk, [feet[0] - at, -60.0, feet[2] + at]);
    husk.yaw = 45.0;
    husk.head_yaw = 45.0;
    husk.pitch = 48.0;
    // A rider moves at its mount's speed.
    p.s.mobs.get_mut(camel).expect("camel").pig.known_speed = [-0.3, 0.0, 0.3];
    // One tick of use past the delay, well within the contact windows.
    let charge = |p: &mut Probe, husk: &mut Mob| {
        husk.use_ticks = spear_duration(p, husk) - 200;
        p.s.spear_use_tick(husk);
        husk.pig.stabbed.iter().map(|&(e, _)| e).collect::<Vec<_>>()
    };
    let (camel_health, target_health) = (health(&p, camel), health(&p, target));
    assert_eq!(charge(&mut p, &mut husk), [target], "the target alone is touched");
    assert!(health(&p, target) < target_health, "the target took no damage");
    assert_eq!(health(&p, camel), camel_health, "the mount was hurt");
    assert_eq!(p.s.mob_ref(camel).expect("camel").vel, [0.0; 3], "the mount was pushed back");
    assert_eq!(husk.last_hurt_mob, Some(Ent::Mob(target)));

    // The player standing where the tip passes: touched on foot, spared once it rides along.
    husk.pig.stabbed.clear();
    p.s.pos = [feet[0] - at, -60.0, feet[2] + at];
    let player = p.s.player_id;
    assert!(charge(&mut p, &mut husk).contains(&player), "setup: the player is out of reach");
    husk.pig.stabbed.clear();
    p.s.mobs.mounts.riding.vehicle = Some(camel);
    assert!(!charge(&mut p, &mut husk).contains(&player), "a fellow rider was touched");

    // Control: from the same place without riding it, the tip does cross the camel husk.
    husk.pig.stabbed.clear();
    husk.mount.vehicle = None;
    assert!(charge(&mut p, &mut husk).contains(&camel), "setup: the tip misses the mount");
}

/// A zombie charging from the back seat of a boat spares the player on its front seat, whose box
/// the tip starts in (before: only a ridden mob counted as a shared vehicle, the player was pushed
/// back at each charge while the boat moved).
#[test]
fn spear_charge_spares_the_player_in_the_same_boat() {
    let (mut p, _dir) = new_world("pig-spear-boat");
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    p.s.game_mode = 0;
    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    let mut boat = crate::minecart::Cart::new(crate::minecart::CKind::Boat(oak), 900_920, [0.5, -60.0, 0.5]);
    let mut zombie = p.s.new_mob(Kind::Zombie, [0.5, -60.0, 0.5], 0.0);
    zombie.equipment[0] = spear_stack(None);
    assert!(p.s.cart_mob_start_riding(&mut boat, &mut zombie), "setup: the zombie boards");
    assert!(p.s.player_start_riding_cart(&mut boat), "setup: the player boards");
    // The player took the front seat: the zombie moves to the back one, facing the bow.
    p.s.boat_seat_mob(&boat, &mut zombie);
    p.s.cart_add(boat);
    zombie.yaw = 0.0;
    zombie.head_yaw = 0.0;
    zombie.pitch = 0.0;
    zombie.pig.known_speed = [0.0, 0.0, 0.1];
    // One tick of use past the delay, well within the contact windows.
    let charge_touches_player = |p: &mut Probe, zombie: &mut Mob| {
        zombie.pig.stabbed.clear();
        zombie.use_ticks = spear_duration(p, zombie) - 200;
        p.s.spear_use_tick(zombie);
        zombie.pig.stabbed.iter().any(|&(e, _)| e == p.s.player_id)
    };
    assert!(!charge_touches_player(&mut p, &mut zombie), "the player in the same boat was touched");
    // Control: from the same place without riding the boat, the player is touched.
    p.s.pcart.vehicle = None;
    assert!(charge_touches_player(&mut p, &mut zombie), "setup: the player is out of reach");
}

#[test]
fn brute_brain_has_no_hunted_recently_slot() {
    // The brute's brain does not register the memory: read ignored, never written.
    let mut p = Mob::new(Kind::Piglin, 1, 1, [0.0; 3], 0.0, test_rng());
    on_new(&mut p);
    if let Some(b) = p.bm.brain.as_mut() {
        b.mem.pig.hunted_recently.set_exp(true, 500);
    }
    let e = p.save();
    let mut brute = Mob::new(Kind::PiglinBrute, 2, 2, [0.0; 3], 0.0, test_rng());
    on_new(&mut brute);
    brute.load(&e);
    assert!(!brute.bm.brain.as_ref().expect("brain").mem.pig.hunted_recently.has());
    if let Some(b) = brute.bm.brain.as_mut() {
        b.mem.pig.hunted_recently.set_exp(true, 500);
    }
    let saved = brute.save();
    let text = format!("{saved:?}");
    assert!(!text.contains("hunted_recently"), "the brute does not save this memory");
}

#[test]
fn golden_spear_kinetic_parameters() {
    let (p, _dir) = new_world("pig-golden-spear");
    let stack = |id: &str| Some(crate::player::Stack { id: id.into(), count: 1, components: None });
    let mut m = Mob::new(Kind::Piglin, 1, 1, [0.0; 3], 0.0, test_rng());
    on_new(&mut m);
    m.equipment[0] = stack("minecraft:golden_spear");
    // Delay 0.7 s, damage up to 13.75 s: 14 + 275 ticks of use.
    assert_eq!(spear_duration(&p, &m), 14 + 275);
    m.equipment[0] = stack("minecraft:golden_sword");
    assert!(p.s.mob_kinetic(&m, 0).is_none() && !p.s.mob_holds_kinetic(&m));
    m.equipment[1] = stack("minecraft:golden_spear");
    assert!(p.s.mob_kinetic(&m, 0).is_none() && p.s.mob_holds_kinetic(&m), "off-hand: non-melee only");
}

#[test]
fn known_speed_is_the_last_tick_displacement() {
    let mut m = Mob::new(Kind::Piglin, 1, 1, [0.0; 3], 0.0, test_rng());
    super::spear::compute_speed(&mut m);
    assert_eq!(m.pig.known_speed, [0.0; 3]);
    m.set_pos([0.5, 0.0, -0.25]);
    super::spear::compute_speed(&mut m);
    assert_eq!(m.pig.known_speed, [0.5, 0.0, -0.25]);
}
