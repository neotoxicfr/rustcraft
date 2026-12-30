//! Frostbite, ice ball, conversions in powder snow, freezing effect and small rules of the other
//! mobs that came with them. The world tests require the
//! test world (`RUSTCRAFT_SOLO_WORLD`, zone 200..231).

use rc_client::Event;
use rc_packets::entity::Meta;
use rc_packets::play::SoundRef;
use rc_proto::nbt::Nbt;

use super::effects::can_affect;
use super::goals::Goal;
use super::jrand::JRand;
use super::mob::{Ent, Mob};
use super::nav::PathType;
use super::spawn::{Group, Reason};
use super::species::{Kind, dims};
use super::variants::Xg;
use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::projectiles::PKind;

fn world(tag: &str, difficulty: &str) -> Option<Probe> {
    let (world, data) = (crate::tests::test_world()?, rc_testdata::version_data()?);
    let dir = super::tests::prep(&world, tag, 0, difficulty, &[]);
    let mut p = Probe::open(&dir, std::sync::Arc::new(data));
    p.run(
        "fill 200 -60 200 231 -60 231 minecraft:stone\nfill 200 -59 200 231 -45 231 minecraft:air\n\
         player 216.5 -59 202.5 0 0\n",
    );
    p.s.game_mode = 0;
    p.s.loaded = true;
    Some(p)
}

fn add(p: &mut Probe, k: Kind, pos: [f64; 3]) -> i32 {
    let m = p.s.new_mob(k, pos, 0.0);
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn take(p: &mut Probe, id: i32) -> (usize, Box<Mob>) {
    let i = p.s.mob_index(id).expect("mob");
    (i, p.s.mobs.list.take(i).expect("mob"))
}

fn ice_ball() -> Option<Stack> {
    Some(Stack { id: "minecraft:ice_ball".into(), count: 1, components: None })
}

fn kinds(p: &Probe) -> Vec<Kind> {
    p.s.mobs.list.iter().map(|m| m.kind).collect()
}

fn level_events(p: &Probe) -> Vec<i32> {
    let kind = |e| if let Event::LevelEvent { kind, .. } = e { Some(kind) } else { None };
    p.take_events().into_iter().filter_map(kind).collect()
}

#[test]
fn species_sheet() {
    let i = Kind::Frostbite.info();
    assert_eq!((i.width, i.height, i.eye, i.tracking, i.xp), (0.6, 1.95, 1.74, 8, 5));
    assert_eq!((i.health, i.speed, i.attack, i.follow, i.armor), (24.0, f64::from(0.21f32), 3.0, 35.0, 2.0));
    assert!(i.burns && i.not_in_peaceful && Kind::Frostbite.undead());
    assert_eq!(dims(Kind::Frostbite, true), (0.49, 0.98, 0.775));
}

/// The immunities of 26.4.1 are independent of each other: before, a silverfish or a slime only
/// ever refused its own effect, a wither skeleton or a spider had its own exception.
#[test]
fn effect_immunities() {
    let refused = |k: Kind| -> Vec<&str> {
        ["infested", "freezing", "oozing", "regeneration", "poison", "wither", "weakness"]
            .into_iter()
            .filter(|e| !can_affect(k, &format!("minecraft:{e}")))
            .collect()
    };
    assert_eq!(refused(Kind::Zombie), ["freezing", "regeneration", "poison"]);
    assert_eq!(refused(Kind::WitherSkeleton), ["freezing", "regeneration", "poison", "wither"]);
    assert_eq!(refused(Kind::Parched), ["freezing", "regeneration", "poison", "weakness"]);
    assert_eq!(refused(Kind::Spider), ["poison"]);
    assert_eq!(refused(Kind::Nautilus), ["poison"]);
    assert_eq!(refused(Kind::PolarBear), ["freezing"]);
    assert_eq!(refused(Kind::Silverfish), ["infested"]);
    assert_eq!(refused(Kind::Slime), ["oozing"]);
    assert!(refused(Kind::Pig).is_empty());
}

/// Both conversions of a zombie are saved apart, each only by the species that go through it.
#[test]
fn conversion_timers_are_saved_apart() {
    let mob = |k: Kind| {
        let mut m = Mob::new(k, 1, 7, [0.5, 0.0, 0.5], 0.0, JRand::new(42));
        m.define_data();
        m
    };
    let read = |e: &Nbt, k: &str| crate::nbtio::int(e, k);
    let mut z = mob(Kind::Zombie);
    (z.x.frost_afflict, z.x.frost_conv, z.x.in_powder_snow) = (139, 250, true);
    (z.x.afflict, z.x.conv_time) = (12, -1);
    let e = z.save();
    assert_eq!((read(&e, "FreezingTime"), read(&e, "FrostbiteConversionTime")), (Some(139), Some(250)));
    // Not under water: its counter is written as not going on.
    assert_eq!((read(&e, "InWaterTime"), read(&e, "DrownedConversionTime")), (Some(-1), Some(-1)));
    let mut back = mob(Kind::Zombie);
    back.load(&e);
    assert_eq!((back.x.frost_afflict, back.x.frost_conv, back.x.conv_time), (139, 250, -1));
    let has = |k: Kind| {
        let e = mob(k).save();
        (e.get("DrownedConversionTime").is_some(), e.get("FrostbiteConversionTime").is_some())
    };
    assert_eq!(has(Kind::Husk), (true, true));
    assert_eq!(has(Kind::Drowned), (false, true));
    assert_eq!(has(Kind::Frostbite), (true, false));
    assert_eq!(has(Kind::ZombieVillager), (false, false));
}

/// 140 ticks in powder snow then 300: zombie to frostbite, husk and drowned to zombie, each with
/// its event; value 19 tells the client from the start of the conversion.
#[test]
fn zombies_convert_in_powder_snow() {
    let Some(mut p) = world("frost-conversion", "normal") else { return };
    crate::nbtio::set(&mut p.s.rules, "minecraft:spawn_mobs", Nbt::Byte(0));
    for (from, to, event) in
        [(Kind::Zombie, Kind::Frostbite, 1056), (Kind::Husk, Kind::Zombie, 1041), (Kind::Drowned, Kind::Zombie, 1058)]
    {
        let id = add(&mut p, from, [216.5, -59.0, 216.5]);
        let (i, mut m) = take(&mut p, id);
        let _ = p.take_events();
        let mut ticks = 0;
        while !m.removed {
            m.x.in_powder_snow = true;
            p.s.variant_post_tick(&mut m);
            m.sync_data();
            ticks += 1;
            if ticks == 139 {
                assert_eq!(m.get(19), Some(&Meta::Bool(false)), "{from:?} not yet");
            } else if ticks == 140 {
                assert_eq!(m.get(19), Some(&Meta::Bool(true)), "{from:?} shakes");
            }
            assert!(ticks < 1000, "{from:?} never converts");
        }
        assert_eq!(ticks, 441, "{from:?}");
        assert_eq!(level_events(&p), [event], "{from:?}");
        p.s.mobs.list.put(i, m);
        assert!(kinds(&p).contains(&to), "{from:?} became {to:?}");
        clear(&mut p);
    }
}

fn clear(p: &mut Probe) {
    for slot in 0..p.s.mobs.list.slots().len() {
        let _ = p.s.mobs.list.take(slot);
    }
    p.s.mobs.drop_empty_slots();
}

/// A frostbite throws by itself (1), hits (2) and strolls (3), where a zombie has its door and
/// village goals; it hits every 30 ticks and lets the water convert it back.
#[test]
fn frostbite_goals() {
    let Some(mut p) = world("frost-goals", "normal") else { return };
    let f = add(&mut p, Kind::Frostbite, [216.5, -59.0, 216.5]);
    let m = p.s.mob_ref(f).expect("frostbite");
    let prio = |test: fn(&Goal) -> bool| m.goals.goals.iter().find(|g| test(&g.goal)).map(|g| g.prio);
    assert_eq!(prio(|g| matches!(g, Goal::Extra(Xg::FrostbiteThrow(_)))), Some(1));
    assert_eq!(prio(|g| matches!(g, Goal::Melee { .. })), Some(2));
    assert_eq!(prio(|g| matches!(g, Goal::Spear(_))), None);
    assert_eq!(super::nav::mob_malus(m, PathType::PowderSnow), 0.0);
}

/// One frostbite in four holds an ice ball at spawn, and never anything else.
#[test]
fn frostbite_equipment() {
    let Some(mut p) = world("frost-equipment", "hard") else { return };
    let mut armed = 0;
    for _ in 0..400 {
        let mut m = p.s.new_mob(Kind::Frostbite, [216.5, -59.0, 216.5], 0.0);
        p.s.finalize_spawn(&mut m, Reason::Natural, &mut Group::default());
        assert!(m.equipment[1..].iter().all(Option::is_none), "{:?}", m.equipment);
        if let Some(held) = &m.equipment[0] {
            assert_eq!(held.id, "minecraft:ice_ball");
            armed += 1;
        }
    }
    assert!((60..140).contains(&armed), "{armed} out of 400");
}

/// Beyond 5 blocks it throws, once it throws it goes on down to 3, closer it hits; nothing in hand,
/// it never throws. Two throws are 15 to 30 ticks apart in Hard, the more so the further away.
#[test]
fn frostbite_throws_ice_balls() {
    let Some(mut p) = world("frost-throw", "hard") else { return };
    let id = add(&mut p, Kind::Frostbite, [216.5, -59.0, 210.5]);
    let (i, mut m) = take(&mut p, id);
    m.on_ground = true;
    m.target = Some(Ent::Player);
    let can = |p: &mut Probe, m: &mut Mob| p.s.frostbite_can_throw(&mut super::frostbite::Throw::default(), m);
    assert!(!can(&mut p, &mut m), "empty hand");
    m.equipment[0] = ice_ball();
    assert!(can(&mut p, &mut m), "8 blocks away");
    p.run("player 216.5 -59 206.5 0 0\n");
    assert!(!can(&mut p, &mut m), "4 blocks away: it comes to hit");
    m.x.ranged = true;
    assert!(can(&mut p, &mut m), "4 blocks away, already throwing");
    p.run("player 216.5 -59 208.0 0 0\n");
    assert!(!can(&mut p, &mut m), "2.5 blocks away");
    p.run("player 216.5 -59 227.0 0 0\n");
    assert!(!can(&mut p, &mut m), "16.5 blocks away");

    p.run("player 216.5 -59 202.5 0 0\n");
    let mut g = super::frostbite::Throw::default();
    assert!(p.s.frostbite_can_throw(&mut g, &mut m));
    let mut thrown = Vec::new();
    for tick in 1..=80 {
        let before = p.s.proj.list.len();
        p.s.frostbite_throw_tick(&mut g, &mut m);
        if p.s.proj.list.len() > before {
            thrown.push(tick);
        }
    }
    // 8 blocks out of 16: halfway between 15 and 30, first counted from the start of the goal.
    assert_eq!(thrown, [23, 45, 67]);
    assert!(m.equipment[0].is_some(), "the one it holds is not used up");
    let ball = p.s.proj.list.first().expect("ball");
    assert_eq!((ball.kind, ball.item.id.as_str()), (PKind::IceBall, "minecraft:ice_ball"));
    let speed = ball.vel.iter().map(|v| v * v).sum::<f64>().sqrt();
    assert!((1.5..1.7).contains(&speed) && ball.vel[2] < -1.4, "{:?}", ball.vel);
    p.s.mobs.list.put(i, m);
}

/// Silent mobs are not imitated, so not drawn either; a frostbite is, a happy ghast no longer.
#[test]
fn parrots_imitate_audible_mobs() {
    let Some(mut p) = world("parrot-silent", "normal") else { return };
    let zombie = add(&mut p, Kind::Zombie, [216.5, -59.0, 216.5]);
    let ghast = add(&mut p, Kind::HappyGhast, [222.5, -55.0, 216.5]);
    let near = [214.5, -59.0, 216.5];
    let who = |silent| super::surface::parrot::Imitator {
        bbox: rc_physics::Aabb { min: near, max: near.map(|v| v + 0.5) },
        center: near,
        alive: true,
        silent,
        source: 6,
    };
    let heard = |p: &mut Probe, silent| {
        let _ = p.take_events();
        (0..64).filter(|_| super::surface::parrot::imitate_nearby(&mut p.s, &who(silent))).count()
    };
    assert!(heard(&mut p, false) > 10, "a zombie");
    assert_eq!(heard(&mut p, true), 0, "a silent imitator");
    let (i, mut m) = take(&mut p, zombie);
    m.x.silent = true;
    p.s.mobs.list.put(i, m);
    assert_eq!(heard(&mut p, false), 0, "a silent zombie and a happy ghast");
    assert!(p.s.mob_ref(ghast).is_some());
    add(&mut p, Kind::Frostbite, [216.5, -59.0, 214.5]);
    assert!(heard(&mut p, false) > 10, "a frostbite");
}

/// A block broken by a silent mob only shows its shards.
#[test]
fn a_silent_mob_breaks_blocks_in_silence() {
    let Some(mut p) = world("silent-break", "normal") else { return };
    let id = add(&mut p, Kind::Sheep, [216.5, -59.0, 216.5]);
    let (i, mut m) = take(&mut p, id);
    let _ = p.take_events();
    p.s.mob_breaks(&m, [216, -60, 216], 1);
    m.x.silent = true;
    p.s.mob_breaks(&m, [216, -60, 216], 1);
    p.s.mobs.list.put(i, m);
    assert_eq!(level_events(&p), [2001, 2014]);
}

/// The gallop starts again from nothing when the rider holds forward and backward together.
#[test]
fn both_keys_stop_the_gallop() {
    let Some(mut p) = world("gallop", "normal") else { return };
    let id = add(&mut p, Kind::Horse, [216.5, -59.0, 216.5]);
    let (i, mut m) = take(&mut p, id);
    let mut left = Vec::new();
    for keys in [1, 3, 2, 0] {
        m.mount.gallop_counter = 7;
        p.s.mobs.mounts.riding.keys = keys;
        p.s.tick_ridden(&mut m);
        left.push(m.mount.gallop_counter);
    }
    p.s.mobs.list.put(i, m);
    assert_eq!(left, [7, 0, 0, 0]);
}

/// Damage from the speed; a hit breaks it with its own sound, heard from where it breaks.
#[test]
fn ice_ball_hurts_and_breaks() {
    for (vel, damage) in
        [([0.0, 0.0, 1.5], 2.0), ([0.0, 0.0, 1.6], 3.0), ([0.0, -0.5, 0.0], 1.0), ([0.0, 0.0, 0.0], 0.0)]
    {
        assert_eq!(crate::projectiles::ice_ball_damage(vel), damage, "{vel:?}");
    }
    let Some(mut p) = world("ice-ball-hit", "normal") else { return };
    p.s.level.time = 6000;
    let pig = add(&mut p, Kind::Pig, [216.5, -59.0, 216.5]);
    let _ = p.take_events();
    let one = ice_ball().expect("stack");
    p.s.throw_ball(PKind::IceBall, one, 0, [216.5, -58.6, 212.5], [0.0, 0.0, 1.0], (1.5, 0.0));
    for _ in 0..10 {
        p.s.proj_visit(0);
    }
    assert!(p.s.proj.list.iter().all(|b| b.removed), "broken");
    assert_eq!(p.s.mob_ref(pig).expect("pig").health, 8.0);
    let id = p.s.sound_id("minecraft:entity.ice_ball.break").expect("known sound");
    let is_it = |s: &SoundRef| matches!(s, SoundRef::Id(i) if *i == id);
    let sounds: Vec<_> = p
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Sound(s) if is_it(&s.sound) => Some((s.category, s.volume)),
            _ => None,
        })
        .collect();
    assert_eq!(sounds, [(6, 0.5)]);
}
