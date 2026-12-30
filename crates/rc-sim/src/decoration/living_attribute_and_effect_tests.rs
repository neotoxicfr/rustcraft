//! What an armor stand or a mannequin shares with every living entity of the game beyond its
//! defaults: the gravity, step height, bounciness and burning time attributes, the effects a
//! command gives it, its splash where it enters the water, its fire longer than its saved short.
//! Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_packets::play::SoundRef;

use super::{DKind, kind_of, set_dbl};
use crate::blocks::probe::Probe;
use crate::nbtio;
use crate::other_dimension_send_tests::{new_world, run};

/// Registry index of the only living decoration of kind `kind`.
fn only(p: &Probe, kind: DKind) -> usize {
    let of_kind: Vec<usize> =
        p.s.deco.live.iter().enumerate().filter(|(_, l)| l.kind == kind && !l.removed).map(|(i, _)| i).collect();
    assert_eq!(of_kind.len(), 1, "one {kind:?}");
    of_kind[0]
}

fn compound(p: &Probe, i: usize) -> &Nbt {
    p.s.live_nbt(i).expect("compound of the decoration")
}

fn vector(p: &Probe, i: usize, key: &str) -> [f64; 3] {
    nbtio::f64s::<3>(compound(p, i).get(key)).unwrap_or_else(|| panic!("no {key}"))
}

fn health(p: &Probe, i: usize) -> f32 {
    super::mannequin::health(compound(p, i))
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.time += 1;
        p.s.deco_tick();
    }
}

/// Address of the elements of list `key`: another one as soon as the list is rebuilt (the new list
/// is made before the old one goes).
fn list_address(e: &Nbt, key: &str) -> *const Nbt {
    nbtio::list(e.get(key)).as_ptr()
}

/// Summons `what` with `data`, in the middle of cell (2, `y`, 2).
fn summon(p: &mut Probe, what: &str, y: f64, data: &str) {
    run(p, &format!("summon minecraft:{what} 2.5 {y} 2.5 {{{data}}}"));
}

/// Lifted 10 blocks above the ground, each falls by its own gravity attribute: none, half, twice.
/// Before: 0.08 whatever the attribute.
#[test]
fn it_falls_by_its_gravity_attribute() {
    for (what, kind) in [("mannequin", DKind::Mannequin), ("armor_stand", DKind::Stand)] {
        for gravity in [0.0, 0.04, 0.16] {
            let (mut p, _dir) = new_world(&format!("deco-gravity-{what}-{gravity}"));
            summon(&mut p, what, -50.0, &format!("attributes:[{{id:\"minecraft:gravity\",base:{gravity:?}d}}]"));
            let i = only(&p, kind);
            ticks(&mut p, 1);
            let speed = vector(&p, i, "Motion")[1];
            assert!((speed + gravity * 0.98).abs() < 1.0e-7, "{what}, gravity {gravity}: {speed} after a tick");
            ticks(&mut p, 9);
            assert_eq!(vector(&p, i, "Pos")[1] == -50.0, gravity == 0.0, "{what}, gravity {gravity}: hovers without");
        }
        // Weightless, whatever the attribute.
        if kind == DKind::Mannequin {
            let (mut p, _dir) = new_world("deco-gravity-weightless");
            summon(&mut p, what, -50.0, "NoGravity:1b,attributes:[{id:\"minecraft:gravity\",base:0.5d}]");
            ticks(&mut p, 10);
            assert_eq!(vector(&p, only(&p, kind), "Pos")[1], -50.0, "weightless");
        }
    }
}

/// Pushed against a bottom slab, it climbs by its own step height: a mannequin's 0.6 and an armor
/// stand's 0 by default, both moved by the attribute. Before: always those defaults.
#[test]
fn it_climbs_a_slab_by_its_step_height_attribute() {
    for (what, kind, step, climbs) in [
        ("mannequin", DKind::Mannequin, None, true),
        ("mannequin", DKind::Mannequin, Some(0.0), false),
        ("mannequin", DKind::Mannequin, Some(0.4), false),
        ("armor_stand", DKind::Stand, None, false),
        ("armor_stand", DKind::Stand, Some(0.5), true),
    ] {
        let (mut p, _dir) = new_world(&format!("deco-step-{what}-{step:?}"));
        run(&mut p, "setblock 3 -60 2 minecraft:smooth_stone_slab[type=bottom]");
        let attributes = step.map_or(String::new(), |s| format!(",attributes:[{{id:\"minecraft:step_height\",base:{s:?}d}}]"));
        summon(&mut p, what, -60.0, &format!("OnGround:1b,Motion:[0.5d,0.0d,0.0d]{attributes}"));
        ticks(&mut p, 1);
        let i = only(&p, kind);
        let height = if climbs { -59.5 } else { -60.0 };
        assert_eq!(vector(&p, i, "Pos")[1], height, "{what}, step height {step:?}");
    }
}

/// A bouncy mannequin caught in a cobweb and thrown up against a ceiling (0.2 above its head, or
/// touching it): the web takes all of its speed before the bounce, whose share of the tick then
/// divides by zero. Its speed stays the one it had: none. Before: a speed that is no number, then
/// a position that is none, for good.
#[test]
fn a_bounce_out_of_a_cobweb_keeps_a_finite_speed() {
    for feet in [-60.0, -59.8] {
        let (mut p, _dir) = new_world(&format!("deco-cobweb-bounce{feet}"));
        run(&mut p, "fill 2 -60 2 2 -59 2 minecraft:cobweb");
        run(&mut p, "setblock 2 -58 2 minecraft:stone");
        summon(&mut p, "mannequin", feet, "NoGravity:1b,attributes:[{id:\"minecraft:bounciness\",base:0.5d}]");
        let i = only(&p, DKind::Mannequin);
        ticks(&mut p, 1);
        assert_ne!(p.s.deco.live[i].stuck, [0.0; 3], "caught in the cobweb");
        run(&mut p, "data merge entity @e[type=minecraft:mannequin,limit=1] {Motion:[0.0d,5.0d,0.0d]}");
        ticks(&mut p, 1);
        assert_eq!(vector(&p, i, "Motion"), [0.0; 3], "from {feet}: no speed left");
        ticks(&mut p, 3);
        let pos = vector(&p, i, "Pos");
        assert!((pos[1] - -59.8).abs() < 1.0e-6, "from {feet}: its head under the ceiling, not at {pos:?}");
    }
}

/// Thrown from the dry cell x 2 into the water of cell x 3, it splashes where it arrived, at its next
/// tick (since 26.4.1 a movement no longer reads the fluids again): sound and game event both. A silent one only gives off the event. Before: both where it left from.
#[test]
fn it_splashes_where_it_enters_the_water() {
    for silent in [false, true] {
        let (mut p, _dir) = new_world(&format!("deco-splash-{silent}"));
        run(&mut p, "setblock 3 -60 2 minecraft:water");
        summon(&mut p, "mannequin", -60.0, &format!("OnGround:1b,Motion:[1.0d,0.0d,0.0d],Silent:{}b", i8::from(silent)));
        p.s.mobs.rec.vib.log.clear();
        ticks(&mut p, 1);
        let there = vector(&p, only(&p, DKind::Mannequin), "Pos");
        assert_eq!(there, [3.5, -60.0, 2.5], "it entered the water");
        assert!(p.s.mobs.rec.vib.log.iter().all(|e| e.0 != "minecraft:splash"), "splash within the movement");
        ticks(&mut p, 1);
        let splash = p.s.sound_id("minecraft:entity.generic.splash").expect("splash sound");
        let sounds: Vec<Option<[f64; 3]>> = p
            .take_events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Sound(s) if matches!(s.sound, SoundRef::Id(id) if id == splash) => Some(s.pos),
                _ => None,
            })
            .collect();
        assert_eq!(sounds, if silent { vec![] } else { vec![Some(there)] }, "silent {silent}: sound");
        let events: Vec<[f64; 3]> =
            p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:splash").map(|e| e.1).collect();
        assert_eq!(events, [there], "silent {silent}: game event");
    }
}

/// `/effect` acts on a mannequin: fire resistance refuses fire until it is cleared or runs out,
/// resistance weakens the damage, a stronger and shorter one gives way to the longer one it hid;
/// the predicates and the data command read the same effects. Before: kept aside for ever, seen by
/// the predicates alone.
#[test]
fn a_command_effect_protects_a_mannequin_until_it_ends() {
    const HIM: &str = "@e[type=minecraft:mannequin,limit=1]";
    let (mut p, _dir) = new_world("deco-effects");
    summon(&mut p, "mannequin", -60.0, "OnGround:1b");
    let i = only(&p, DKind::Mannequin);
    let id = p.s.deco.live[i].id;
    let burn = |p: &mut Probe| p.s.mannequin_hurt(id, "minecraft:in_fire", 1.0, None, None);
    let told = |events: &[Event]| -> Vec<bool> {
        let of_him = |e: &Event| match e {
            Event::Entity(EntityEvent::Effect { id: of, .. }) if *of == id => Some(true),
            Event::Entity(EntityEvent::RemoveEffect { id: of, .. }) if *of == id => Some(false),
            _ => None,
        };
        events.iter().filter_map(of_him).collect()
    };
    // Cleared by a command.
    let given = run(&mut p, &format!("effect give {HIM} minecraft:fire_resistance infinite"));
    assert_eq!(told(&given), [true], "given");
    ticks(&mut p, 30);
    assert!(!burn(&mut p), "protected");
    run(&mut p, &format!("effect give {HIM} minecraft:speed infinite"));
    let cleared = run(&mut p, &format!("effect clear {HIM} minecraft:fire_resistance"));
    assert_eq!(told(&cleared), [false], "cleared");
    assert!(burn(&mut p), "burnt once cleared");
    assert_eq!(health(&p, i), 19.0);
    run(&mut p, &format!("effect clear {HIM}"));
    assert_eq!(compound(&p, i).get("active_effects"), None, "no effect left");
    // Run out: 20 ticks, its list counted down in place.
    run(&mut p, &format!("effect give {HIM} minecraft:fire_resistance 1"));
    let list = list_address(compound(&p, i), "active_effects");
    ticks(&mut p, 19);
    assert_eq!(list_address(compound(&p, i), "active_effects"), list, "no list rebuilt while it lasts");
    assert!(!burn(&mut p), "protected to its last tick");
    let _ = p.take_events();
    ticks(&mut p, 1);
    assert_eq!(told(&p.take_events()), [false], "ran out");
    assert!(burn(&mut p), "burnt once it ran out");
    assert_eq!(health(&p, i), 18.0);
    // A stronger, shorter resistance hides the longer one, then gives way to it.
    run(&mut p, &format!("effect give {HIM} minecraft:resistance 60 0"));
    run(&mut p, &format!("effect give {HIM} minecraft:resistance 1 3"));
    let level = |p: &mut Probe, amplifier: i32, duration: i32| {
        let effect = format!("{{\"minecraft:resistance\":{{amplifier:{amplifier},duration:{duration}}}}}");
        let predicate = format!("{{condition:\"minecraft:entity_properties\",entity:\"this\",predicate:{{effects:{effect}}}}}");
        let saved = format!("{{active_effects:[{{id:\"minecraft:resistance\",amplifier:{amplifier}b,duration:{duration}}}]}}");
        run(p, &format!("execute as {HIM} if predicate {predicate}"));
        run(p, &format!("execute if entity @e[type=minecraft:mannequin,nbt={saved}]"));
    };
    level(&mut p, 3, 20);
    ticks(&mut p, 19);
    level(&mut p, 3, 1);
    p.s.deco.live[i].hurt_cooldown = 0;
    assert!(p.s.mannequin_hurt(id, "minecraft:cactus", 5.0, None, None));
    assert_eq!(health(&p, i), 17.0, "80 % resisted");
    ticks(&mut p, 1);
    level(&mut p, 0, 1180);
    // The highest levels, saved past the signed byte, still stop all of it.
    for amplifier in [255, 250, 200, 128] {
        run(&mut p, &format!("effect clear {HIM}"));
        run(&mut p, &format!("effect give {HIM} minecraft:resistance infinite {amplifier}"));
        p.s.deco.live[i].hurt_cooldown = 0;
        assert!(p.s.mannequin_hurt(id, "minecraft:cactus", 5.0, None, None));
        assert_eq!(health(&p, i), 17.0, "resistance {amplifier}");
    }
}

/// A mob's effects are those the predicates read: its own, not an empty list.
#[test]
fn a_predicate_reads_the_effects_of_a_mob() {
    let (mut p, _dir) = new_world("mob-effect-predicate");
    run(&mut p, "summon minecraft:pig 2.5 -60 2.5 {NoAI:1b}");
    run(&mut p, "effect give @e[type=minecraft:pig] minecraft:speed infinite 2");
    let has = |amplifier: i32| {
        format!(
            "execute as @e[type=minecraft:pig] if predicate {{condition:\"minecraft:entity_properties\",entity:\"this\",\
             predicate:{{effects:{{\"minecraft:speed\":{{amplifier:{amplifier}}}}}}}}}"
        )
    };
    run(&mut p, &has(2));
    let src = p.s.server_source();
    assert!(!p.s.perform(src, &has(1)).0, "another amplifier");
}

/// Lightning and lava set it on fire for its burning time attribute, longer than the short the
/// game saves: it burns on to the end, shown burning, while its compound holds the short the game
/// would save. A command writing another counter is obeyed. Before: the counter turned negative and
/// the fire went out at once.
#[test]
fn a_fire_longer_than_its_saved_short_burns_on() {
    let (mut p, _dir) = new_world("deco-long-fire");
    summon(&mut p, "mannequin", -60.0, "OnGround:1b,Fire:-1s,attributes:[{id:\"minecraft:burning_time\",base:256.0d}]");
    let i = only(&p, DKind::Mannequin);
    let id = p.s.deco.live[i].id;
    p.s.mannequin_struck_by_lightning(id);
    assert_eq!(p.s.deco_fire_at(i), 160 * 256, "8 s times 256");
    let _ = p.take_events();
    ticks(&mut p, 1);
    assert_eq!(p.s.deco_fire_at(i), 160 * 256 - 1, "one tick burnt");
    let saved = (160 * 256 - 1) as u16 as i16;
    assert_eq!(compound(&p, i).get("Fire"), Some(&Nbt::Short(saved)), "the game's saved form");
    let burning = "execute as @e[type=minecraft:mannequin] if predicate {condition:\"minecraft:entity_properties\",\
                   entity:\"this\",predicate:{flags:{is_on_fire:true}}}";
    run(&mut p, burning);
    // Announced to a client that comes back in view: burning.
    let e = compound(&p, i).clone();
    p.s.deco_announce_to(crate::lan::Audience::HOST, id, &e, false);
    let flags = p.take_events().into_iter().find_map(|e| match e {
        Event::Entity(EntityEvent::Data { id: of, values }) if of == id => {
            values.into_iter().find(|(k, _)| *k == 0).map(|(_, v)| v)
        }
        _ => None,
    });
    assert_eq!(flags, Some(rc_packets::entity::Meta::Byte(1)), "announced burning");
    // Lava: 15 s times 256, past what an unsigned short holds.
    p.s.deco_ignite_at(i, 300);
    ticks(&mut p, 2);
    assert_eq!(p.s.deco_fire_at(i), 300 * 256 - 2, "lit by lava");
    run(&mut p, "data merge entity @e[type=minecraft:mannequin,limit=1] {Fire:1s}");
    assert_eq!(p.s.deco_fire_at(i), 1, "written by a command");
    ticks(&mut p, 1);
    assert_eq!(p.s.deco_fire_at(i), 0, "burnt out");
}

/// The position and the velocity are written over the lists the compound holds, tick after tick;
/// a missing or malformed list is made anew.
#[test]
fn a_moving_decoration_rebuilds_no_list() {
    let (mut p, _dir) = new_world("deco-in-place");
    summon(&mut p, "armor_stand", -40.0, "");
    let i = only(&p, DKind::Stand);
    let lists = |p: &Probe| ["Pos", "Motion"].map(|k| list_address(compound(p, i), k));
    let before = (lists(&p), vector(&p, i, "Pos"));
    ticks(&mut p, 5);
    assert_ne!(vector(&p, i, "Pos"), before.1, "it falls");
    assert_eq!(lists(&p), before.0, "same lists");

    let v = [1.0, -2.0, 0.5];
    for held in [
        None,
        Some(Nbt::List(vec![])),
        Some(Nbt::List(vec![Nbt::Double(4.0), Nbt::Double(5.0)])),
        Some(Nbt::List(vec![Nbt::Float(4.0), Nbt::Double(5.0), Nbt::Double(6.0)])),
        Some(Nbt::List(vec![Nbt::Double(4.0), Nbt::Double(5.0), Nbt::Double(6.0)])),
    ] {
        let mut e = Nbt::Compound(vec![("id".into(), Nbt::String("minecraft:armor_stand".into()))]);
        if let Some(held) = held {
            nbtio::set(&mut e, "Motion", held);
        }
        set_dbl(&mut e, "Motion", v);
        assert_eq!(nbtio::f64s::<3>(e.get("Motion")), Some(v));
        assert_eq!(kind_of(&e), Some(DKind::Stand), "the other fields untouched");
    }
}
