//! Goals, anger and attachment of creatures: the enderman's lasting anger and its teleport's
//! sounds, the careful step of a crouching cat, the wild cat won over by a player, players too high
//! to flee from, leads, camels, the panics of every species, the rider of a strider, night in a data
//! pack dimension.
//! Fresh flat world: the 26.3 cache and the client jar are required (the tests FAIL without them).

use std::path::PathBuf;

use rc_client::Event;
use rc_proto_v777::play::SoundRef;

use super::goals::surface_goals::SGoal;
use super::goals::{Food, Goal, Who, max_head_y};
use super::jrand::JRand;
use super::leash::{Anchor, Holder, Leash};
use super::mob::{Ent, Mob, MoveOp};
use super::species::Kind;
use crate::blocks::probe::{Probe, state_string};
use crate::player::Stack;
use crate::server::Server;

/// Height of a creature's feet on the floor of the flat world.
const Y: f64 = -60.0;

/// Flat world at time of day `time`, stone floor east of the player (survival, on the ground).
fn world(tag: &str, time: i64) -> (Probe, PathBuf) {
    let (mut p, dir) = crate::tests_g3f13::open(&format!("m28-{tag}"));
    p.run("fill -4 -61 -12 36 -61 12 minecraft:stone\nfill -4 -60 -12 36 -50 12 minecraft:air\n");
    p.s.on_ground = true;
    p.s.mobs.rng = JRand::new(0x5EED_0028);
    set_time(&mut p, time);
    let _ = p.take_events();
    (p, dir)
}

fn set_time(p: &mut Probe, time: i64) {
    match p.s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
        Some(c) => c.1 = time,
        None => p.s.clocks.push(("minecraft:overworld".into(), time)),
    }
}

/// A creature on the ground, its own random source seeded, out of the list.
fn creature(p: &mut Probe, kind: Kind, pos: [f64; 3], seed: i64) -> Mob {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.rng = JRand::new(seed);
    m.on_ground = true;
    m
}

/// The same, added to the world.
fn spawn(p: &mut Probe, kind: Kind, pos: [f64; 3], seed: i64) -> i32 {
    let m = creature(p, kind, pos, seed);
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn mob(p: &Probe, id: i32) -> &Mob {
    p.s.mob_ref(id).expect("creature")
}

fn mob_mut(p: &mut Probe, id: i32) -> &mut Mob {
    let i = p.s.mob_index(id).expect("creature");
    p.s.mobs.list.get_mut(i).expect("creature")
}

fn run_ticks(p: &mut Probe, n: u32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// Ticks the server until `done` holds, at most `limit` ticks.
fn ticks_until(p: &mut Probe, limit: u32, mut done: impl FnMut(&Probe) -> bool) -> bool {
    (0..limit).any(|_| {
        run_ticks(p, 1);
        done(p)
    })
}

/// Positions of the sounds `name` among `events`.
fn sounds_at(p: &Probe, events: &[Event], name: &str) -> Vec<[f64; 3]> {
    let id = p.s.sound_id(name).expect("known sound");
    let is_it = |s: &SoundRef| matches!(s, SoundRef::Id(i) if *i == id);
    events
        .iter()
        .filter_map(|e| match e {
            Event::Sound(s) if is_it(&s.sound) => s.pos,
            _ => None,
        })
        .collect()
}

// ---------- Enderman ----------

/// An enderman at night, 12 blocks from the player who looks the other way.
fn enderman_behind_the_player(p: &mut Probe) -> i32 {
    p.s.yaw = 90.0;
    p.s.pitch = 0.0;
    spawn(p, Kind::Enderman, [12.5, Y, 0.5], 0x0E4D_E2A9)
}

fn after_the_player(p: &mut Probe, id: i32) {
    let m = mob_mut(p, id);
    m.target = Some(Ent::Player);
    Server::enderman_target_changed(m, None);
}

/// An enderman that lost its target takes the player again without another stare as long as its
/// anger lasts. Fails on the code before (its anger was never started: once its target lost, it
/// forgot the player).
#[test]
fn an_enderman_stays_angry_after_losing_its_target() {
    let (mut p, _dir) = world("enderman-anger", 18_000);
    let id = enderman_behind_the_player(&mut p);
    after_the_player(&mut p, id);
    run_ticks(&mut p, 1);
    let m = mob(&p, id);
    assert_eq!(m.anger_uuid, Some(p.s.uuid), "angry at the player");
    assert!(m.anger_end > p.s.time, "anger running: until {} at {}", m.anger_end, p.s.time);
    let m = mob_mut(&mut p, id);
    m.target = None;
    Server::enderman_target_changed(m, Some(Ent::Player));
    assert!(!mob(&p, id).creepy, "setup: calm");
    let again = ticks_until(&mut p, 40, |p| mob(p, id).target == Some(Ent::Player));
    assert!(again, "the enderman forgot the player it was angry at");
    assert!(mob(&p, id).creepy, "not menacing again");
}

/// Hit by a player who does not look at it, an enderman ends up menacing them as if stared at: its
/// anger makes its stare objective take over from its retaliation, and the stare it notes outlives
/// the target dropped in between. Fails on the code before (retaliation alone).
#[test]
fn a_hit_enderman_becomes_menacing() {
    let (mut p, _dir) = world("enderman-hit", 18_000);
    let id = enderman_behind_the_player(&mut p);
    run_ticks(&mut p, 3);
    let i = p.s.mob_index(id).expect("enderman");
    let mut m = p.s.mobs.list.take(i).expect("enderman");
    let from = p.s.pos;
    assert!(p.s.mob_hurt(&mut m, "minecraft:player_attack", 1.0, Some(Ent::Player), Some(from)), "hit refused");
    m.set_pos([12.5, Y, 0.5]);
    p.s.mobs.list.put(i, m);
    let menacing = ticks_until(&mut p, 60, |p| mob(p, id).target == Some(Ent::Player) && mob(p, id).stared_at);
    assert!(menacing, "never menacing: target {:?}, stared {}", mob(&p, id).target, mob(&p, id).stared_at);
}

/// The anger is saved and read back, its end and whom it is at, and finds its target again. One
/// that was never angry saves 0. Fails on the code before (neither was written nor read).
#[test]
fn the_enderman_s_anger_is_saved() {
    let (mut p, _dir) = world("enderman-save", 18_000);
    let id = enderman_behind_the_player(&mut p);
    let never = [Kind::Enderman, Kind::PolarBear, Kind::IronGolem, Kind::Wolf];
    let never = never.map(|k| creature(&mut p, k, [12.5, Y, 0.5], 1).save().get("anger_end_time").cloned());
    assert_eq!(never, [0, 0, 0, -1].map(|end| Some(rc_proto::nbt::Nbt::Long(end))), "never angry");
    after_the_player(&mut p, id);
    run_ticks(&mut p, 1);
    let end = mob(&p, id).anger_end;
    let saved = mob(&p, id).save();
    assert_eq!(saved.get("anger_end_time"), Some(&rc_proto::nbt::Nbt::Long(end)));
    assert_eq!(crate::nbtio::uuid(saved.get("angry_at")), Some(p.s.uuid));
    mob_mut(&mut p, id).removed = true;
    let mut back = creature(&mut p, Kind::Enderman, [12.5, Y, 0.5], 3);
    back.load(&saved);
    back.uuid = 0x28;
    assert_eq!((back.anger_end, back.anger_uuid), (end, Some(p.s.uuid)), "read back");
    let id = back.id;
    p.s.add_mob(back);
    run_ticks(&mut p, 1);
    let m = mob(&p, id);
    assert!(m.target == Some(Ent::Player) && m.creepy, "after its player again: {:?}, creepy {}", m.target, m.creepy);
}

/// A dead player is forgiven: the enderman loses its anger, its open mouth and its speed. With the
/// rule off, it stays angry at them. Fails on the code before (forgiven, it kept its speed and its
/// open mouth, having lost its target behind their back).
#[test]
fn a_forgiven_player_calms_the_enderman() {
    let (mut p, _dir) = world("enderman-forgives", 18_000);
    let id = enderman_behind_the_player(&mut p);
    let calm = mob(&p, id).attrs.speed.value();
    after_the_player(&mut p, id);
    run_ticks(&mut p, 1);
    assert!(mob(&p, id).attrs.speed.value() > calm, "setup: faster after its player");
    p.s.life.vit.dead = true;
    run_ticks(&mut p, 2);
    assert_eq!(mob(&p, id).anger_uuid, Some(p.s.uuid), "not forgiven: still angry");
    p.s.life.vit.dead = false;
    after_the_player(&mut p, id);
    p.s.forgive_dead_player();
    let m = mob(&p, id);
    assert_eq!((m.target, m.anger_uuid, m.creepy, m.stared_at), (None, None, false, false), "forgiven");
    assert_eq!(m.attrs.speed.value(), calm, "speed bonus kept");
}

/// A neutral creature that kills its player itself forgives them like the others around: its anger
/// ends with the hit. Back a few blocks away, the player is left alone. With the rule off, it stays
/// angry. Fails on the code before (the killer, out of the list while it hit, was not walked).
#[test]
fn the_killer_itself_forgives_the_player() {
    for kind in [Kind::Enderman, Kind::Wolf, Kind::PolarBear, Kind::IronGolem, Kind::ZombifiedPiglin] {
        for forgives in [true, false] {
            let (mut p, _dir) = world(&format!("killer-{kind:?}-{forgives}"), 18_000);
            let rule = rc_proto::nbt::Nbt::Byte(i8::from(forgives));
            crate::nbtio::set(&mut p.s.rules, "minecraft:forgive_dead_players", rule);
            // Eyes on the sky: no stare.
            p.s.pitch = -90.0;
            let near = [p.s.pos[0] + 1.2, Y, p.s.pos[2]];
            let id = spawn(&mut p, kind, near, 0x28);
            after_the_player(&mut p, id);
            run_ticks(&mut p, 1);
            assert!(mob(&p, id).angry_at_player(p.s.uuid, p.s.player_id), "{kind:?}: setup: not angry");
            p.s.life.vit.health = 0.5;
            assert!(ticks_until(&mut p, 100, |p| p.s.life.vit.dead), "{kind:?}: setup: never killed the player");
            let m = mob(&p, id);
            let angry = m.angry_at_player(p.s.uuid, p.s.player_id);
            assert_eq!(angry, !forgives, "{kind:?}, rule {forgives}: angry once its player is dead");
            if !forgives {
                continue;
            }
            assert_eq!((m.target, m.anger_end, m.creepy), (None, -1, false), "{kind:?}: forgiven");
            run_ticks(&mut p, 5);
            p.s.perform_respawn();
            p.s.pitch = -90.0;
            p.s.pos = [near[0] - 6.0, Y, near[2]];
            let again = ticks_until(&mut p, 400, |p| mob(p, id).target == Some(Ent::Player));
            assert!(!again, "{kind:?}: after the player back in the game");
        }
    }
}

/// Worlds saved before the anger end was dated: the ticks left count from the load; a dated end wins.
/// Fails on the code before (the old field was not read).
#[test]
fn the_old_ticks_of_anger_left_are_read() {
    use rc_proto::nbt::Nbt;
    let (mut p, _dir) = world("old-anger", 6_000);
    p.s.time = 5_000;
    let mut end = |kind: Kind, dated: Option<i64>| {
        let mut e = vec![("id".to_owned(), Nbt::String(kind.info().name.into())), ("AngerTime".to_owned(), Nbt::Int(200))];
        e.extend(dated.map(|t| ("anger_end_time".to_owned(), Nbt::Long(t))));
        p.s.next_entity += 1;
        let id = p.s.next_entity;
        let id = p.s.adopt_with_passengers(id, &Nbt::Compound(e), None).expect("read");
        mob(&p, id).anger_end
    };
    for kind in [Kind::Enderman, Kind::Wolf, Kind::PolarBear, Kind::IronGolem, Kind::ZombifiedPiglin, Kind::Bee] {
        assert_eq!(end(kind, None), 5_200, "{kind:?}: ticks left");
        assert_eq!(end(kind, Some(5_050)), 5_050, "{kind:?}: dated end");
    }
    assert_eq!(end(Kind::Cow, None), end(Kind::Cow, Some(1)), "a cow has no anger");
}

/// The two sounds of an enderman's teleport both come from where it arrives; a silent one makes
/// neither, nor the trail of particles. Fails on the code before (one stayed at the start, and a
/// silent enderman still made it, with the trail).
#[test]
fn an_enderman_is_heard_where_it_arrives() {
    let (mut p, _dir) = world("enderman-sounds", 18_000);
    let mut m = creature(&mut p, Kind::Enderman, [12.5, Y, 0.5], 1);
    let teleport = "minecraft:entity.enderman.teleport";
    let trail = |evs: &[Event]| evs.iter().filter(|e| matches!(e, Event::LevelEvent { kind: 2018, .. })).count();
    assert!(p.s.enderman_teleport(&mut m, [20.5, Y, 4.5]), "teleport refused");
    let evs = p.take_events();
    assert_eq!(sounds_at(&p, &evs, teleport), vec![m.pos(); 2]);
    assert_eq!(trail(&evs), 1);
    m.x.silent = true;
    assert!(p.s.enderman_teleport(&mut m, [12.5, Y, 0.5]), "teleport refused");
    let evs = p.take_events();
    assert_eq!((sounds_at(&p, &evs, teleport).len(), trail(&evs)), (0, 0), "silent enderman");
}

/// An enderman after a creature of the world takes it again at each pass of its objective: daylight
/// does not send it away while it fights. Fails on the code before (dated once, when first taken).
#[test]
fn an_enderman_s_fight_is_dated_at_each_pass() {
    let (mut p, _dir) = world("enderman-fight", 18_000);
    let cow = spawn(&mut p, Kind::Cow, [14.5, Y, 0.5], 2);
    let mut m = creature(&mut p, Kind::Enderman, [12.5, Y, 0.5], 1);
    m.target = Some(Ent::Mob(cow));
    m.tick_count = 700;
    let mut base = super::goals::TBase::new(false, false);
    assert!(p.s.target_continue(&mut base, &mut m), "the chase goes on");
    assert_eq!(m.target_change_time, 700);
}

// ---------- Cats ----------

/// A crouching cat steps carefully: magma spares it, redstone ore stays dark, slime does not hold
/// it back, and its steps and landings are not heard. Running, or for a zombie, all of it happens.
/// Fails on the code before (no creature ever stepped carefully).
#[test]
fn a_crouching_cat_steps_carefully() {
    let (mut p, _dir) = world("careful-cat", 6_000);
    p.run("setblock 10 -61 0 minecraft:magma_block\nsetblock 14 -61 0 minecraft:slime_block\n");
    let mut hurt = |kind: Kind, crouching: bool| {
        p.run("setblock 12 -61 0 minecraft:redstone_ore\n");
        let mut m = creature(&mut p, kind, [10.5, Y, 0.5], 1);
        m.surf.crouching = crouching;
        let health = m.health;
        p.s.mob_step_on(&mut m);
        let burnt = m.health < health;
        m.set_pos([12.5, Y, 0.5]);
        p.s.mob_step_on(&mut m);
        let lit = state_string(&p.s, p.s.get([12, -61, 0])).contains("lit=true");
        m.set_pos([14.5, Y, 0.5]);
        m.vel = [0.2, 0.0, 0.0];
        p.s.mob_step_on(&mut m);
        let braked = m.vel[0] < 0.2;
        m.set_pos([20.5, Y, 0.5]);
        let before = p.s.mobs.rec.vib.log.len();
        for _ in 0..12 {
            m.on_ground = true;
            m.vel = [0.3, -0.08, 0.0];
            p.s.mob_move(&mut m, [0.3, -0.08, 0.0]);
        }
        let heard = p.s.mobs.rec.vib.log[before..].iter().any(|e| e.0 == "minecraft:step");
        (burnt, lit, braked, heard)
    };
    for kind in [Kind::Cat, Kind::Ocelot] {
        assert_eq!(hurt(kind, true), (false, false, false, false), "crouching {kind:?}");
        assert_eq!(hurt(kind, false), (true, true, true, true), "{kind:?} walking as usual");
    }
    assert_eq!(hurt(Kind::Zombie, true), (true, true, true, true), "a zombie is never careful");
}

/// The posture the careful step follows is the one of the asked speed 0.6 alone.
#[test]
fn only_the_slow_approach_is_careful() {
    let (mut p, _dir) = world("careful-speed", 6_000);
    let mut cat = creature(&mut p, Kind::Cat, [10.5, Y, 0.5], 1);
    let mut careful = |speed: f64| {
        cat.move_ctl.op = MoveOp::MoveTo;
        cat.move_ctl.speed_mod = speed;
        super::surface::custom_ai_step(&mut p.s, &mut cat);
        cat.steps_carefully()
    };
    assert_eq!([careful(0.6), careful(0.8), careful(1.33)], [true, false, false]);
}

/// A wild cat drawn by a fish ends up settling on its player, who may then move without scaring it.
/// Fails on the code before (the choice was not made: any move scared it for good).
#[test]
fn a_wild_cat_settles_on_the_player_who_tempts_it() {
    let (mut p, _dir) = world("tempted-cat", 6_000);
    let held = 36 + p.s.held as usize;
    p.s.slots[held] = Some(Stack { id: "minecraft:cod".into(), count: 1, components: None });
    let mut cat = creature(&mut p, Kind::Cat, [3.5, Y, 0.5], 7);
    let mut g = Goal::Tempt {
        speed: 0.6,
        food: Food::Tag("minecraft:cat_food"),
        scare: true,
        stop: 2.5,
        calm: 0,
        p: [0.0; 3],
        prot: [0.0; 2],
        on: false,
        selected: None,
    };
    assert!(p.s.goal_can_use(&mut g, &mut cat), "setup: not tempted");
    p.s.goal_start(&mut g, &mut cat);
    let moved_without_scare = |p: &mut Probe, g: &mut Goal, cat: &mut Mob| {
        p.s.pos[2] += 0.2;
        let goes_on = p.s.goal_can_continue(g, cat);
        p.s.pos[2] -= 0.2;
        goes_on
    };
    assert!(p.s.goal_can_continue(&mut g, &mut cat), "a still player does not scare it");
    assert!(!moved_without_scare(&mut p, &mut g, &mut cat), "a move scares it at first");
    let mut passes = 0;
    while !matches!(g, Goal::Tempt { selected: Some(_), .. }) {
        passes += 1;
        assert!(passes < 6_000, "never settled in 6,000 passes of one chance in 300");
        p.s.goal_tick(&mut g, &mut cat);
    }
    p.s.goal_stop(&mut g, &mut cat);
    let Goal::Tempt { calm, on, .. } = &mut g else { unreachable!() };
    (*calm, *on) = (0, true);
    assert!(moved_without_scare(&mut p, &mut g, &mut cat), "scared by the player it settled on");
}

// ---------- Fleeing, following, leads ----------

/// A player more than 3 blocks above a rabbit does not make it flee; within that height, it does.
/// Fails on the code before (only the distance counted).
#[test]
fn a_player_too_high_is_not_fled() {
    let (mut p, _dir) = world("too-high", 6_000);
    let mut flees = |height: f64| {
        p.s.pos = [10.5, Y + height, 2.5];
        (0..30).any(|seed| {
            let mut rabbit = creature(&mut p, Kind::Rabbit, [10.5, Y, 0.5], seed);
            let mut g = Goal::Avoid { who: Who::Player, max: 8.0, walk: 2.2, sprint: 2.2, from: None, path: None };
            p.s.goal_can_use(&mut g, &mut rabbit)
        })
    };
    assert!(!flees(5.0), "fled a player 5 blocks above");
    assert!(flees(2.0), "never fled a player 2 blocks above");
}

fn on_lead(holder: Option<Holder>) -> Option<Box<Leash>> {
    Some(Box::new(Leash { holder, anchor: Anchor::Uuid(1), angular: 0.0, home: None }))
}

/// A parrot on a lead does not walk after the creature it follows; one whose lead has not found its
/// holder again does. Fails on the code before (the lead was not looked at).
#[test]
fn a_parrot_on_a_lead_does_not_follow() {
    let (mut p, _dir) = world("led-parrot", 6_000);
    let cow = spawn(&mut p, Kind::Cow, [16.5, Y, 0.5], 2);
    let mut walks = |leash: Option<Box<Leash>>| {
        let mut parrot = creature(&mut p, Kind::Parrot, [10.5, Y, 0.5], 1);
        parrot.leash = leash;
        let mut g = Goal::Surf(SGoal::FollowMob { following: Some(cow), recalc: 0, old_water: 0.0 });
        p.s.goal_tick(&mut g, &mut parrot);
        !parrot.nav.is_done()
    };
    assert!(walks(None), "free parrot");
    assert!(walks(on_lead(None)), "lead still looking for its holder");
    assert!(!walks(on_lead(Some(Holder::Player))), "parrot held on a lead");
}

/// A parrot goes after a creature even while it falls over dead, as long as it is there. Fails on
/// the code before (a dying one was left out).
#[test]
fn a_parrot_follows_a_dying_creature() {
    let (mut p, _dir) = world("dying-parrot", 6_000);
    let cow = spawn(&mut p, Kind::Cow, [12.5, Y, 0.5], 2);
    let m = mob_mut(&mut p, cow);
    (m.health, m.dead) = (0.0, true);
    let mut parrot = creature(&mut p, Kind::Parrot, [10.5, Y, 0.5], 1);
    let mut g = Goal::Surf(SGoal::FollowMob { following: None, recalc: 0, old_water: 0.0 });
    assert!(p.s.goal_can_use(&mut g, &mut parrot), "the dying cow is not followed");
}

/// A sniffer on a lead never searches the ground. Fails on the code before.
#[test]
fn a_sniffer_on_a_lead_never_searches() {
    let (mut p, _dir) = world("led-sniffer", 6_000);
    let mut m = creature(&mut p, Kind::Sniffer, [10.5, Y, 0.5], 1);
    let brain = m.bm.brain.take().expect("sniffer brain");
    assert!(super::brainy::sniffer::can_sniff(&m, &brain), "free sniffer");
    m.leash = on_lead(Some(Holder::Player));
    assert!(!super::brainy::sniffer::can_sniff(&m, &brain), "sniffer held on a lead");
}

/// The panics of the fox, the turtle and the panda, objectives of their own, count like the common
/// one: a panicking partner is refused, and a panicking animal is not called back to its holder.
/// Fails on the code before (only the common objective was known).
#[test]
fn every_species_panic_counts() {
    for (n, kind) in [Kind::Fox, Kind::Turtle, Kind::Panda, Kind::Cow].into_iter().enumerate() {
        let (mut p, _dir) = world(&format!("panic-{n}"), 6_000);
        let partner = spawn(&mut p, kind, [12.5, Y, 0.5], 2);
        mob_mut(&mut p, partner).in_love = 600;
        mob_mut(&mut p, partner).age = 0;
        let mut m = creature(&mut p, kind, [10.5, Y, 0.5], 1);
        (m.in_love, m.age) = (600, 0);
        assert_eq!(p.s.free_partner_among(&mut m, p.s.mobs.list.iter()), Some(partner), "{kind:?}: calm partner");
        let panics: Vec<_> = mob_mut(&mut p, partner).goals.goals.iter_mut().filter(|w| w.goal.is_panic()).collect();
        assert_eq!(panics.len(), 1, "{kind:?}: one panic objective");
        panics.into_iter().for_each(|w| w.running = true);
        assert_eq!(p.s.free_partner_among(&mut m, p.s.mobs.list.iter()), None, "{kind:?}: panicking partner");

        // On a lead held 4 blocks away.
        let uuid = p.s.uuid;
        let mut called_back = |panicking: bool| {
            let mut led = creature(&mut p, kind, [4.5, Y, 0.5], 1);
            led.leash = Some(Box::new(Leash {
                holder: Some(Holder::Player),
                anchor: Anchor::Uuid(uuid),
                angular: 0.0,
                home: None,
            }));
            led.goals.goals.iter_mut().filter(|w| w.goal.is_panic()).for_each(|w| w.running = panicking);
            p.s.leash_tick(&mut led);
            !led.nav.is_done()
        };
        assert!(called_back(false), "{kind:?}: calm, joins its holder");
        assert!(!called_back(true), "{kind:?}: called back while panicking");
    }
}

// ---------- Camel ----------

/// A camel turns its head 30 degrees at most from its body, and a sitting one keeps its body still
/// whatever its head does. Fails on the code before (75 degrees, and the body followed the head).
#[test]
fn a_sitting_camel_keeps_its_body_still() {
    assert_eq!([max_head_y(Kind::Camel), max_head_y(Kind::CamelHusk), max_head_y(Kind::Cow)], [30.0, 30.0, 75.0]);
    let (mut p, _dir) = world("camel", 6_000);
    let mut turned = |sits: bool| {
        let mut m = creature(&mut p, Kind::Camel, [10.5, Y, 0.5], 1);
        m.old = m.pos();
        m.mount.last_pose_tick = if sits { -1 } else { 0 };
        p.s.time = 1_000;
        for _ in 0..15 {
            m.head_yaw = 170.0;
            p.s.body_rotation(&mut m);
        }
        m.body_yaw != 0.0
    };
    assert!(!turned(true), "sitting camel");
    assert!(turned(false), "standing camel");
}

// ---------- Strider ----------

/// A creature steering a strider strolls over lava like the strider alone: lava costs it nothing.
/// On foot it keeps away from it. Fails on the code before (the rider's own dislikes were read).
#[test]
fn the_rider_of_a_strider_does_not_mind_lava() {
    let (mut p, _dir) = world("strider", 6_000);
    p.run("fill 8 -61 -4 16 -61 4 minecraft:lava\n");
    let mut strider = creature(&mut p, Kind::Strider, [12.5, Y, 0.5], 1);
    let mut rider = creature(&mut p, Kind::Zombie, [12.5, Y, 0.5], 2);
    let lava = [10, -61, 0];
    let minds = |p: &Probe, m: &Mob| super::nav::DrawView::new(&p.s, m).has_malus(&p.s, m, lava);
    assert!(!minds(&p, &strider), "setup: a strider alone does not mind");
    assert!(minds(&p, &rider), "on foot");
    assert!(p.s.mob_start_riding(&mut rider, &mut strider, true), "not mounted");
    let id = strider.id;
    p.s.add_mob(strider);
    assert_eq!(p.s.steered_mount(&rider).map(|v| v.id), Some(id), "setup: not steering");
    assert!(!minds(&p, &rider), "the rider of a strider");
}

// ---------- Night in a data pack dimension ----------

/// A data pack dimension of the overworld's type has nights: dark outside, players sleep there, the
/// undead burn by day, bees go home, creakings wake, eyeblossoms open, turtle eggs hatch and cats
/// bring gifts at their hours. One of the End's type has neither day nor night. Fails on the code
/// before (only the dimension named like the overworld had a night).
#[test]
fn a_pack_dimension_of_the_overworld_type_has_nights() {
    let (mut p, _dir) = world("pack-night", 18_000);
    p.run("setblock 2 -60 0 minecraft:red_bed[facing=east,part=foot]\nsetblock 3 -60 0 minecraft:red_bed[facing=east,part=head]\n");
    p.s.pos = [1.5, Y, 1.5];
    let outside = |p: &Probe| (p.s.is_dark_outside(), p.s.bright_outside());
    assert_eq!(outside(&p), (true, false), "overworld at night");

    p.s.wgs.add_dimension_for_test("test:meadow", "minecraft:overworld");
    p.s.wgs.add_dimension_for_test("test:isles", "minecraft:the_end");
    for still in ["test:isles", "minecraft:the_end", "minecraft:the_nether"] {
        p.s.dim.rename(still);
        for time in [18_000, 6_000] {
            set_time(&mut p, time);
            assert_eq!(outside(&p), (false, false), "{still} at {time}");
        }
    }
    // Bees at home, creakings awake, eyeblossoms open, chance of turtle eggs and of a cat's gift.
    let hours = |p: &mut Probe, time: i64| {
        set_time(p, time);
        let s = &p.s;
        let night = (super::wild::bee::stay_in_hive(s), super::recent::creaking_active(s), s.eyeblossom_should_open());
        (night, s.turtle_egg_hatch_chance(), s.cat_gift_chance())
    };
    let burns = |p: &mut Probe| {
        set_time(p, 6_000);
        let mut z = creature(p, Kind::Zombie, [10.5, Y, 0.5], 1);
        (0..2_000).any(|_| {
            p.s.sun_burn(&mut z);
            z.fire > 0
        })
    };
    p.s.dim.rename("test:isles");
    for time in [0, 6_000, 18_000, 21_500] {
        assert_eq!(hours(&mut p, time), ((false, false, None), 0.002, 0.0), "End type at {time}");
    }
    assert!(!burns(&mut p), "burnt without a day");
    p.s.dim.rename("test:meadow");
    assert_eq!(hours(&mut p, 0), ((false, false, Some(false)), 0.002, 0.7), "pack dimension at dawn");
    assert_eq!(hours(&mut p, 6_000), ((false, false, Some(false)), 0.002, 0.0), "at noon");
    assert_eq!(hours(&mut p, 18_000), ((true, true, Some(true)), 0.002, 0.0), "at midnight");
    assert_eq!(hours(&mut p, 21_500), ((true, true, Some(true)), 1.0, 0.0), "before dawn");
    assert!(burns(&mut p), "a zombie does not burn at noon in the pack dimension");
    set_time(&mut p, 6_000);
    assert_eq!(outside(&p), (false, true), "pack dimension at noon");
    set_time(&mut p, 18_000);
    assert_eq!(outside(&p), (true, false), "pack dimension at midnight");
    assert!(p.s.use_bed([2, -60, 0]));
    let asleep = p.s.life.vit.sleeping;
    p.s.dim.rename("minecraft:overworld");
    assert_eq!(asleep, Some([3, -60, 0]), "lying down in the pack dimension");
}

/// The undead burn by day only: at night, a strong light next to a zombie under the open sky does
/// nothing to it. Fails on the code before (the light alone decided).
#[test]
fn a_lamp_does_not_burn_a_zombie_at_night() {
    let (mut p, _dir) = world("lamp", 18_000);
    p.run("setblock 11 -60 0 minecraft:glowstone\ntick 2\n");
    let mut burns = |time: i64| {
        set_time(&mut p, time);
        let mut z = creature(&mut p, Kind::Zombie, [10.5, Y, 0.5], 1);
        assert!(p.s.magic_light(z.block_pos()) > 0.5, "setup: bright cell at {time}");
        (0..2_000).any(|_| {
            p.s.sun_burn(&mut z);
            z.fire > 0
        })
    };
    assert!(!burns(18_000), "burnt at night by a lamp");
    assert!(burns(6_000), "never burnt at noon");
}

// ---------- Panic of a tamed animal ----------

/// A tamed wolf, cat or parrot that panics far from its owner teleports to them; a wild one, or one
/// told to sit, does not. Fails on the code before for the wolf and the cat.
#[test]
fn a_tamed_animal_panics_toward_its_owner() {
    let (mut p, _dir) = world("tame-panic", 6_000);
    let owner = p.s.uuid;
    let mut joins = |kind: Kind, tame: bool, sit: bool| {
        // Ten draws of a place at each try: one try in many finds none.
        (0..20).any(|seed| {
            let mut m = creature(&mut p, kind, [20.5, Y, 0.5], seed);
            m.tame = tame;
            m.owner = tame.then_some(owner);
            m.ordered_to_sit = sit;
            super::surface::panic_tick(&mut p.s, &mut m, 1.5);
            super::mth::dist2(m.pos(), p.s.pos) < 36.0
        })
    };
    for kind in [Kind::Wolf, Kind::Cat, Kind::Parrot] {
        assert!(joins(kind, true, false), "{kind:?} did not join its owner");
        assert!(!joins(kind, true, true), "{kind:?} told to sit");
        assert!(!joins(kind, false, false), "wild {kind:?}");
    }
}
