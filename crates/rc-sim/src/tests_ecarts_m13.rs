//! The items creatures use: start and end of the use (vibrations, flag the clients read), what the
//! wandering trader and the fox eat or drink. Fresh flat world; the 26.3 data cache and the client
//! jar are required (absent: FAILURE).

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;
use rc_proto_v777::play::{SoundPacket, SoundRef};

use crate::blocks::probe::Probe;
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::mobs::villager::trader::TGoal;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::server::Server;

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;
/// Where the creature stands, looking south.
const CARRIER: [f64; 3] = [0.5, G, 0.5];
const START: &str = "minecraft:item_interact_start";
const FINISH: &str = "minecraft:item_interact_finish";

/// A world with monsters, the player far from what happens, no event logged yet.
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    p.s.pos = [-12.5, G, -12.5];
    p.s.life.vit.health = 20.0;
    p
}

fn stack(id: &str) -> Option<Stack> {
    Some(Stack { id: id.into(), count: 1, components: None })
}

fn compound(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Places in the log of the game events named `ev`.
fn logged(p: &Probe, ev: &str) -> Vec<usize> {
    let log = &p.s.mobs.rec.vib.log;
    log.iter().enumerate().filter(|(_, e)| e.0 == ev).map(|(i, _)| i).collect()
}

/// Sounds the host's client got since the last read, with their names.
fn heard(p: &Probe) -> Vec<(String, SoundPacket)> {
    let sounds = p.s.data.registry("minecraft:sound_event").expect("sound registry");
    let named = |s: SoundPacket| match &s.sound {
        SoundRef::Id(i) => (sounds.entries[*i as usize].clone(), s),
        SoundRef::Named(n) => (format!("{n:?}"), s),
    };
    p.take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Sound(s) => Some(named(s)),
            _ => None,
        })
        .collect()
}

/// What the clients are told of the use: 1 uses an item, 2 with the off hand.
fn use_flags(m: &mut Mob) -> i8 {
    m.sync_data();
    match m.get(8) {
        Some(Meta::Byte(b)) => *b,
        other => panic!("living flags: {other:?}"),
    }
}

fn mob(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> Mob {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.tick_count = 1;
    m
}

fn add(p: &mut Probe, m: Mob) -> i32 {
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn spawn(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> i32 {
    let m = mob(p, kind, pos);
    add(p, m)
}

/// Runs `f` on a mob taken out of the list, as during its tick.
fn with_mob<T>(p: &mut Probe, id: i32, f: impl FnOnce(&mut Server, &mut Mob) -> T) -> T {
    let i = p.s.mob_index(id).expect("mob");
    let mut m = p.s.mobs.list.take(i).expect("mob");
    let r = f(&mut p.s, &mut m);
    p.s.mobs.list.put(i, m);
    r
}

// ---------- Start and end of a use ----------

/// A pillager loading its crossbow at the player starts the use with a vibration and ends it with
/// another, once loaded, before it shoots; the clients see it use an item meanwhile. Fails on the
/// code before (no vibration).
#[test]
fn a_loading_crossbow_vibrates_at_both_ends() {
    let mut p = world("m13-crossbow");
    p.s.pos = [0.5, G, 6.5];
    let mut m = mob(&mut p, Kind::Pillager, CARRIER);
    m.equipment[0] = stack("minecraft:crossbow");
    let id = add(&mut p, m);
    p.s.mobs.rec.vib.log.clear();
    let mut seen_using = false;
    for _ in 0..200 {
        let flags = with_mob(&mut p, id, |s, m| {
            s.tick_mob(m);
            use_flags(m)
        });
        seen_using |= flags == 1;
        if !logged(&p, FINISH).is_empty() {
            break;
        }
    }
    assert!(seen_using, "setup: the pillager never loads");
    assert_eq!((logged(&p, START).len(), logged(&p, FINISH).len()), (1, 1));
    let held = p.s.mob_ref(id).expect("pillager").equipment[0].clone().expect("crossbow");
    assert!(crate::items::component(&held, "minecraft:charged_projectiles").is_some(), "loaded");
    assert_eq!(with_mob(&mut p, id, |_, m| use_flags(m)), 0);
}

/// A skeleton draws its bow, in either hand, then lets go of it before the arrow leaves: one start,
/// one end, the off hand told apart and remembered. Fails on the code before (no vibration, flag 8
/// never raised for a skeleton: the bow was not seen drawn).
#[test]
fn a_skeleton_is_seen_drawing_its_bow() {
    for (hand, drawing) in [(0usize, 1i8), (1, 3)] {
        let mut p = world(&format!("m13-bow-{hand}"));
        run(&mut p, "time set midnight");
        let target = spawn(&mut p, Kind::Zombie, [0.5, G, 8.5]);
        let mut m = mob(&mut p, Kind::Skeleton, CARRIER);
        m.equipment = Default::default();
        m.equipment[hand] = stack("minecraft:bow");
        crate::mobs::brains::reassess_weapon(&p.s, &mut m);
        let id = add(&mut p, m);
        p.s.mobs.rec.vib.log.clear();
        let mut drawn = 0;
        for _ in 0..200 {
            let flags = with_mob(&mut p, id, |s, m| {
                m.target = Some(Ent::Mob(target));
                s.tick_mob(m);
                use_flags(m)
            });
            if !p.s.proj.list.is_empty() {
                assert_eq!(flags, drawing & 2, "hand {hand}: the bow is let go with the arrow");
                break;
            }
            drawn += i32::from(flags == drawing);
        }
        assert!(drawn >= 20, "hand {hand}: seen drawing for {drawn} ticks");
        assert_eq!((logged(&p, START).len(), logged(&p, FINISH).len()), (1, 1), "hand {hand}");
    }
}

/// The use is that of the item it started with: another item in the hand ends it, with the
/// vibration of the first one (a bow gives one off, a spear is silent). Fails on the code before
/// (the use went on with the new item).
#[test]
fn another_item_in_hand_ends_the_use_of_the_first() {
    let mut p = world("m13-swap");
    let mut m = mob(&mut p, Kind::Zombie, CARRIER);
    for (used, other, vibrations) in [("bow", "iron_spear", 1), ("iron_spear", "bow", 0)] {
        p.s.mobs.rec.vib.log.clear();
        m.equipment[0] = stack(&format!("minecraft:{used}"));
        p.s.mob_start_using(&mut m, 0);
        p.s.mob_use_tick(&mut m);
        assert_eq!(m.use_ticks, 1);
        m.equipment[0] = stack(&format!("minecraft:{other}"));
        p.s.mob_use_tick(&mut m);
        assert_eq!(m.use_ticks, -1, "{used} swapped for {other}");
        assert_eq!((logged(&p, START).len(), logged(&p, FINISH).len()), (vibrations, vibrations), "{used}");
    }
    m.equipment[0] = None;
    p.s.mob_start_using(&mut m, 0);
    assert_eq!(m.use_ticks, -1, "nothing to use in an empty hand");
}

/// A mob killed while it uses an item lets go of it first. Fails on the code before (no vibration).
#[test]
fn death_ends_the_use_first() {
    let mut p = world("m13-death");
    let mut m = mob(&mut p, Kind::Pillager, CARRIER);
    m.equipment[0] = stack("minecraft:crossbow");
    p.s.mob_start_using(&mut m, 0);
    assert!(p.s.mob_hurt(&mut m, "minecraft:generic_kill", 1000.0, None, None) && m.dead, "setup: killed");
    let (finish, die) = (logged(&p, FINISH), logged(&p, "minecraft:entity_die"));
    assert_eq!((finish.len(), die.len()), (1, 1));
    assert!(finish[0] < die[0], "let go before the death is told");
    assert_eq!((m.use_ticks, use_flags(&mut m)), (-1, 0));
}

// ---------- Food and drink ----------

/// The wandering trader drinks in 32 ticks with its own sound every 4 ticks from the 9th tick on,
/// once more at the end, then the `drink` event; the emptied potion leaves its bottle and ends
/// without a vibration. Fails on the code before (a sound too many at the start, none at the end, no
/// event, no vibration).
#[test]
fn the_trader_drinks_like_any_creature() {
    for (potion, sound, left) in
        [(true, "drink_potion", "minecraft:glass_bottle"), (false, "drink_milk", "minecraft:bucket")]
    {
        let mut p = world(&format!("m13-trader-{sound}"));
        let mut m = mob(&mut p, Kind::WanderingTrader, CARRIER);
        assert!(p.s.give_mob_effect(&mut m, "minecraft:speed", 1200, 0));
        p.s.mobs.rec.vib.log.clear();
        let mut goal = TGoal::UseItem { potion };
        p.s.tgoal_start(&mut goal, &mut m);
        assert_eq!((logged(&p, START).len(), use_flags(&mut m)), (1, 1), "{sound}");
        let _ = heard(&p);
        let mut at = Vec::new();
        for tick in 1..=32 {
            assert!(p.s.tgoal_can_continue(&mut goal, &mut m), "{sound}: over at tick {tick}");
            p.s.mob_use_tick(&mut m);
            for (name, s) in heard(&p) {
                assert_eq!(name, format!("minecraft:entity.wandering_trader.{sound}"));
                assert!(s.volume == 0.5 && (0.9..1.0).contains(&s.pitch), "{sound}: {} {}", s.volume, s.pitch);
                at.push(tick);
            }
        }
        assert_eq!(at, [9, 13, 17, 21, 25, 29, 32], "{sound}");
        assert!(!p.s.tgoal_can_continue(&mut goal, &mut m) && use_flags(&mut m) == 0, "{sound}: over");
        assert_eq!((logged(&p, "minecraft:drink").len(), logged(&p, FINISH).len()), (1, 0), "{sound}");
        assert_eq!(m.equipment[0].as_ref().map(|s| s.id.as_str()), Some(left));
        let effects: Vec<_> = m.x.effects.iter().map(|e| e.id.as_str()).collect();
        let expected: &[&str] = if potion { &["minecraft:speed", "minecraft:invisibility"] } else { &[] };
        assert_eq!(effects, expected, "{sound}");
    }
}

/// A fox finishing its food makes the sound of the meal and the food's own, and gets the effects of
/// a suspicious stew, whose bowl it is left with. Fails on the code before (one sound, no effect).
#[test]
fn a_fox_eats_with_both_sounds_and_the_stew_effects() {
    let mut p = world("m13-fox");
    let mut fox = mob(&mut p, Kind::Fox, CARRIER);
    fox.equipment[0] = stack("minecraft:sweet_berries");
    let _ = heard(&p);
    p.s.mob_consume(&mut fox, 0);
    let sounds = heard(&p);
    assert!(sounds.len() == 2 && sounds.iter().all(|(n, _)| n == "minecraft:entity.generic.eat"), "{sounds:?}");
    assert!(sounds[1].1.volume == 1.0 && (0.6..1.4).contains(&sounds[1].1.pitch));
    assert_eq!(logged(&p, "minecraft:eat").len(), 1);

    let mut stew = stack("minecraft:suspicious_stew").expect("stew");
    let effect = |id: &str, ticks: Option<i32>| {
        let mut e = vec![("id", Nbt::String(id.into()))];
        e.extend(ticks.map(|t| ("duration", Nbt::Int(t))));
        compound(e)
    };
    let list = Nbt::List(vec![effect("minecraft:night_vision", Some(100)), effect("minecraft:weakness", None)]);
    crate::items::set_component(&mut stew, "minecraft:suspicious_stew_effects", list);
    fox.equipment[0] = Some(stew);
    p.s.mob_consume(&mut fox, 0);
    let effects: Vec<_> = fox.x.effects.iter().map(|e| (e.id.as_str(), e.dur)).collect();
    assert_eq!(effects, [("minecraft:night_vision", 100), ("minecraft:weakness", 160)]);
    assert_eq!(fox.equipment[0].as_ref().map(|s| s.id.as_str()), Some("minecraft:bowl"));
}
