//! The items creatures use: start and end of the use (vibrations, flag the clients read), what the
//! wandering trader and the fox eat or drink, and the spears of mobs and players (target taken off
//! its vehicle, speeds of riders, targets left out, any item carrying the component). Fresh flat
//! world; the 26.3 data cache and the client jar are required (absent: FAILURE).

use crossbeam_channel::Receiver;
use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;
use rc_packets::play::{PlayerPosition, SoundPacket, SoundRef};

use crate::blocks::probe::Probe;
use crate::dims::rel;
use crate::minecart::{CKind, Cart};
use crate::mobs::goals::Goal;
use crate::mobs::mob::{Ent, Mob, Passenger};
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::mobs::villager::trader::TGoal;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::server::Server;

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;
/// Where the carrier of the spear stands, looking south.
const CARRIER: [f64; 3] = [0.5, G, 0.5];
const START: &str = "minecraft:item_interact_start";
const FINISH: &str = "minecraft:item_interact_finish";
const MOUNT: &str = "minecraft:entity_mount";
const DISMOUNT: &str = "minecraft:entity_dismount";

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

/// Position and mob of each game event named `ev`, in order; the log is emptied.
fn told_by_mobs(p: &mut Probe, ev: &str) -> Vec<([f64; 3], i32)> {
    let log = std::mem::take(&mut p.s.mobs.rec.vib.log);
    log.into_iter()
        .filter(|e| e.0 == ev)
        .map(|e| match e.2 {
            Some(Src::Living(Ent::Mob(id))) => (e.1, id),
            Some(Src::Living(Ent::Player)) => (e.1, p.s.player_id),
            _ => panic!("{ev} without a living author"),
        })
        .collect()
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
    m.head_yaw = 0.0;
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

fn health(p: &Probe, id: i32) -> f32 {
    p.s.mob_ref(id).expect("mob").health
}

/// `rider` in the list, set on a horse in the list; returns the horse.
fn on_a_horse(p: &mut Probe, rider: i32, horse_at: [f64; 3]) -> i32 {
    let horse = spawn(p, Kind::Horse, horse_at);
    with_mob(p, horse, |s, h| {
        let i = s.mob_index(rider).expect("rider");
        let mut r = s.mobs.list.take(i).expect("rider");
        assert!(s.mob_start_riding(&mut r, h, true), "setup: not mounted");
        s.mobs.list.put(i, r);
    });
    horse
}

fn boat_at(id: i32, pos: [f64; 3]) -> Cart {
    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    Cart::new(CKind::Boat(oak), id, pos)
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

// ---------- The spear and the vehicles ----------

/// A zombie at [`CARRIER`] lowering `weapon`, its delay just over, moving south at `speed` blocks
/// per tick.
fn charger(p: &mut Probe, weapon: Option<Stack>, speed: f64) -> Mob {
    let mut m = mob(p, Kind::Zombie, CARRIER);
    m.age = 0;
    m.equipment[0] = weapon;
    lower(p, &mut m);
    m.pig.known_speed = [0.0, 0.0, speed];
    m
}

/// The mob's spear lowered, its delay just over.
fn lower(p: &mut Probe, m: &mut Mob) {
    p.s.mob_stop_using(m);
    p.s.mob_start_using(m, 0);
    m.use_ticks = p.s.mob_kinetic(m, 0).expect("spear").delay;
}

/// A mob's fast charge takes its target off what carries it, a mob or a player, a mount or a boat:
/// the `entity_dismount` event is given at the vehicle. A slow one hurts without dismounting. Fails
/// on the code before (nobody left its mount).
#[test]
fn a_mob_spear_takes_its_target_off_its_vehicle() {
    let ahead = [0.5, G, 2.5];
    let mut p = world("m13-unhorse");
    let rider = spawn(&mut p, Kind::Villager, ahead);
    let horse = on_a_horse(&mut p, rider, ahead);
    let mut slow = charger(&mut p, stack("minecraft:iron_spear"), 0.05);
    let full = health(&p, rider);
    p.s.spear_use_tick(&mut slow);
    assert!(health(&p, rider) < full, "setup: out of reach");
    assert_eq!(p.s.mob_ref(rider).expect("rider").mount.vehicle, Some(horse), "too slow to unhorse");

    let mut fast = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
    p.s.mobs.rec.vib.log.clear();
    p.s.spear_use_tick(&mut fast);
    assert_eq!(p.s.mob_ref(rider).expect("rider").mount.vehicle, None, "unhorsed");
    assert!(p.s.mob_ref(horse).expect("horse").mount.passengers.is_empty());
    assert_eq!(told_by_mobs(&mut p, DISMOUNT), [(ahead, rider)]);

    // The player, on a horse then in a boat.
    let mut p = world("m13-unhorse-player");
    p.s.pos = ahead;
    let horse = spawn(&mut p, Kind::Horse, ahead);
    assert!(with_mob(&mut p, horse, |s, h| s.player_start_riding(h)), "setup: the player mounts");
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
    p.s.spear_use_tick(&mut m);
    assert_eq!(p.s.player_vehicle_id(), None, "the player unhorsed");

    let mut p = world("m13-unboat-player");
    p.s.pos = ahead;
    let mut boat = boat_at(900_913, ahead);
    assert!(p.s.player_start_riding_cart(&mut boat), "setup: the player boards");
    p.s.cart_add(boat);
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
    m.pitch = 15.0; // seated low
    p.s.spear_use_tick(&mut m);
    assert_eq!(p.s.player_vehicle_id(), None, "the player out of the boat");
}

/// The player's fast charge takes a villager out of a boat. Fails on the code before (only off a
/// mob).
#[test]
fn the_player_spear_takes_a_villager_out_of_a_boat() {
    let mut p = world("m13-unboat");
    p.s.pos = CARRIER;
    (p.s.yaw, p.s.pitch) = (0.0, 0.0);
    let ahead = [0.5, G, 3.5];
    let mut boat = boat_at(900_914, ahead);
    let villager = spawn(&mut p, Kind::Villager, ahead);
    with_mob(&mut p, villager, |s, m| assert!(s.cart_mob_start_riding(&mut boat, m), "setup: the villager boards"));
    p.s.cart_add(boat);
    let spear = stack("minecraft:iron_spear").expect("spear");
    let kin = p.s.kinetic_weapon(&spear).expect("kinetic weapon");
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(spear);
    p.s.proj_player.known_move = [0.0, 0.0, 0.8];
    let full = health(&p, villager);
    p.s.player_kinetic_tick(0, crate::player_spear::KINETIC_USE_TICKS - kin.delay, &kin);
    assert!(health(&p, villager) < full, "setup: out of reach");
    assert_eq!(p.s.mob_ref(villager).expect("villager").mount.vehicle, None, "out of the boat");
}

/// The riders of a skeleton trap and those of `/ride` give off `entity_mount` at their vehicle, a
/// rider that gets off `entity_dismount`, and a vehicle that ejects its riders starts with the last.
/// Fails on the code before (no event for a mob, riders ejected from the first).
#[test]
fn riders_tell_when_they_mount_and_dismount() {
    let mut p = world("m13-ride");
    let (zombie, horse) = (spawn(&mut p, Kind::Zombie, CARRIER), spawn(&mut p, Kind::Horse, [4.5, G, 4.5]));
    p.s.mobs.rec.vib.log.clear();
    let one = |kind: &str| format!("@e[type=minecraft:{kind},limit=1]");
    run(&mut p, &format!("ride {} mount {}", one("zombie"), one("horse")));
    assert_eq!(told_by_mobs(&mut p, MOUNT), [([4.5, G, 4.5], zombie)]);
    run(&mut p, &format!("ride {} dismount", one("zombie")));
    assert_eq!(told_by_mobs(&mut p, DISMOUNT), [([4.5, G, 4.5], zombie)]);

    // The first zombie gets on a camel with another: the second one leaves first.
    let (camel, second) = (spawn(&mut p, Kind::Camel, [8.5, G, 8.5]), spawn(&mut p, Kind::Husk, CARRIER));
    with_mob(&mut p, camel, |s, c| {
        for id in [zombie, second] {
            let i = s.mob_index(id).expect("rider");
            let mut r = s.mobs.list.take(i).expect("rider");
            assert!(s.mob_start_riding(&mut r, c, true), "setup: not mounted");
            s.mobs.list.put(i, r);
        }
        s.eject_passengers(c);
        assert!(c.mount.passengers.is_empty());
    });
    let left: Vec<i32> = told_by_mobs(&mut p, DISMOUNT).into_iter().map(|(_, id)| id).collect();
    assert_eq!(left, [second, zombie]);

    let mut trap = p.s.mobs.list.take(p.s.mob_index(horse).expect("horse")).expect("horse");
    p.s.trap_trigger(&mut trap);
    assert_eq!(told_by_mobs(&mut p, MOUNT).len(), 4, "the four riders of the trap");
}

/// `/ride` onto a boat or a minecart gives off the same event as onto a mob, for a creature, the host
/// and a guest; the player who comes back in its saved boat makes none. Fails on the code before (a
/// sculk sensor heard nothing).
#[test]
fn the_ride_command_is_heard_on_boats_and_minecarts() {
    let mut p = world("m13-ride-carts");
    let _packets = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [-8.5, G, -8.5]);
    let guest = p.s.lan.as_ref().expect("open game").guests[0].ctx.as_ref().expect("guest").player_id;
    let host = p.s.player_id;
    let zombie = spawn(&mut p, Kind::Zombie, CARRIER);
    let at = [4.5, G, 4.5];
    for (i, vehicle) in ["oak_boat", "minecart"].into_iter().enumerate() {
        let kind = if i == 0 { boat_at(0, at).kind } else { CKind::Rideable };
        for (j, (who, id)) in [("@e[type=minecraft:zombie,limit=1]", zombie), ("Guest", guest), ("@a[name=!Guest,limit=1]", host)]
            .into_iter()
            .enumerate()
        {
            let cart = 900_920 + (10 * i + j) as i32;
            p.s.cart_add(Cart::new(kind, cart, at));
            p.s.mobs.rec.vib.log.clear();
            run(&mut p, &format!("ride {who} mount @e[type=minecraft:{vehicle},limit=1]"));
            assert_eq!(p.s.cart_ref(cart).expect("vehicle").passengers.len(), 1, "{who} on a {vehicle}");
            let log = std::mem::take(&mut p.s.mobs.rec.vib.log);
            let told: Vec<_> = log.into_iter().filter(|e| e.0 == MOUNT).map(|e| (e.1, e.2)).collect();
            let author = if id == zombie { Ent::Mob(zombie) } else { Ent::Player };
            assert_eq!(told, [(at, Some(Src::Living(author)))], "{who} on a {vehicle}");
            if (i, j) == (0, 2) {
                // The host leaves the game in the boat, then comes back.
                p.s.pdata.root = p.s.player_nbt();
                p.s.player_stop_riding_cart();
                p.s.carts.list.clear();
                p.s.mobs.rec.vib.log.clear();
                p.s.load_root_vehicle();
                assert!(p.s.pcart.vehicle.is_some(), "setup: back in the boat");
                assert_eq!(logged(&p, MOUNT).len(), 0, "a silent return");
            }
            run(&mut p, &format!("ride {who} dismount"));
            p.s.carts.list.clear();
        }
    }
    p.s.lan_close();
}

/// Game events of a rider, in order: mounted or not, where, by whom.
fn ride_events(p: &mut Probe) -> Vec<(bool, [f64; 3], i32)> {
    let host = p.s.player_id;
    let log = std::mem::take(&mut p.s.mobs.rec.vib.log);
    log.into_iter()
        .filter(|e| e.0 == MOUNT || e.0 == DISMOUNT)
        .map(|e| match e.2 {
            Some(Src::Living(Ent::Mob(id))) => (e.0 == MOUNT, e.1, id),
            Some(Src::Living(Ent::Player)) => (e.0 == MOUNT, e.1, host),
            _ => panic!("{} without a living author", e.0),
        })
        .collect()
}

/// A mob that changes form gets off its vehicle with the event and its new form takes the seat
/// without one, on a chicken or in a boat (which keeps no rider that is gone). Its first rider gets
/// off then on the new form, both told, and the others get off. Fails on the code before (no event at
/// all; the new form fell out of the boat).
#[test]
fn a_change_of_form_moves_the_riders_like_the_game() {
    let mut p = world("m13-convert");
    let at = [4.5, G, 4.5];
    let chicken = spawn(&mut p, Kind::Chicken, at);
    let mut baby = mob(&mut p, Kind::Zombie, at);
    crate::mobs::interact::set_baby(&mut baby);
    with_mob(&mut p, chicken, |s, c| assert!(s.mob_start_riding(&mut baby, c, true), "setup: on the chicken"));
    p.s.mobs.rec.vib.log.clear();
    let drowned = p.s.converted(&mut baby, Kind::Drowned, true, true);
    assert_eq!(ride_events(&mut p), [(false, at, baby.id)], "off the chicken");
    assert_eq!((baby.mount.vehicle, drowned.mount.vehicle), (None, Some(chicken)));
    assert_eq!(p.s.mob_ref(chicken).expect("chicken").mount.passengers, [Passenger::Mob(drowned.id)]);

    let mut boat = boat_at(900_940, at);
    let mut sick = mob(&mut p, Kind::ZombieVillager, at);
    assert!(p.s.cart_mob_start_riding(&mut boat, &mut sick), "setup: in the boat");
    p.s.cart_add(boat);
    p.s.mobs.rec.vib.log.clear();
    let cured = p.s.converted(&mut sick, Kind::Villager, false, false);
    assert_eq!(ride_events(&mut p), [(false, at, sick.id)], "out of the boat");
    assert_eq!(cured.mount.vehicle, Some(900_940));
    assert_eq!(p.s.cart_ref(900_940).expect("boat").passengers, [Passenger::Mob(cured.id)]);

    // Three piglins on a hoglin.
    let mut hoglin = mob(&mut p, Kind::Hoglin, at);
    let [first, second, third] = [(); 3].map(|()| spawn(&mut p, Kind::Piglin, at));
    for id in [first, second, third] {
        with_mob(&mut p, id, |s, r| assert!(s.mob_start_riding(r, &mut hoglin, true), "setup: on the hoglin"));
    }
    p.s.mobs.rec.vib.log.clear();
    let zoglin = p.s.converted(&mut hoglin, Kind::Zoglin, true, false);
    assert_eq!(ride_events(&mut p), [(false, at, first), (true, at, first), (false, at, second), (false, at, third)]);
    assert_eq!(zoglin.mount.passengers, [Passenger::Mob(first)]);
    let vehicle = |id: i32| p.s.mob_ref(id).expect("piglin").mount.vehicle;
    assert_eq!((vehicle(first), vehicle(second)), (Some(zoglin.id), None));

    // The player on a pig that lightning turns.
    let mut pig = mob(&mut p, Kind::Pig, at);
    p.s.pos = at;
    assert!(p.s.player_start_riding(&mut pig), "setup: on the pig");
    p.s.mobs.rec.vib.log.clear();
    let piglin = p.s.converted(&mut pig, Kind::ZombifiedPiglin, false, true);
    let host = p.s.player_id;
    assert_eq!(ride_events(&mut p), [(false, at, host), (true, at, host)]);
    assert_eq!(p.s.mobs.mounts.riding.vehicle, Some(piglin.id));
}

/// A shulker that teleports gets off its boat first, which is told at the boat and leaves the seat
/// free. Fails on the code before (no event, the boat kept its passenger).
#[test]
fn a_teleporting_shulker_leaves_its_boat() {
    let mut p = world("m13-shulker");
    let at = [4.5, G, 4.5];
    let mut boat = boat_at(900_950, at);
    let mut shulker = mob(&mut p, Kind::Shulker, at);
    assert!(p.s.cart_mob_start_riding(&mut boat, &mut shulker), "setup: in the boat");
    p.s.cart_add(boat);
    p.s.mobs.rec.vib.log.clear();
    assert!((0..200).any(|_| p.s.shulker_teleport(&mut shulker)), "setup: never teleports");
    assert_eq!(ride_events(&mut p), [(false, at, shulker.id)]);
    assert!(p.s.cart_ref(900_950).expect("boat").passengers.is_empty() && shulker.mount.vehicle.is_none());
}

/// A skeleton that shoots while it steers a spider turns the spider toward its target too, by 30
/// degrees at most a tick. Fails on the code before (the spider kept its own rotation).
#[test]
fn an_archer_turns_its_mount_toward_the_target() {
    let mut p = world("m13-jockey");
    run(&mut p, "time set midnight");
    let target = spawn(&mut p, Kind::Villager, [8.5, G, 0.5]);
    let spider = spawn(&mut p, Kind::Spider, CARRIER);
    let mut archer = mob(&mut p, Kind::Skeleton, CARRIER);
    archer.equipment[0] = stack("minecraft:bow");
    with_mob(&mut p, spider, |s, v| assert!(s.mob_start_riding(&mut archer, v, true), "setup: mounted"));
    archer.target = Some(Ent::Mob(target));
    let mut goal = Goal::Bow {
        speed: 1.0,
        min_interval: 20,
        radius2: 225.0,
        attack_time: -1,
        see: 30,
        cw: false,
        back: false,
        strafe: 0,
    };
    p.s.mobs.get_mut(spider).expect("spider").yaw = 0.0;
    p.s.goal_tick(&mut goal, &mut archer);
    assert_eq!(p.s.mob_ref(spider).expect("spider").yaw, -30.0, "the target is to the east");
}

/// The spear of a mob takes the player off a cushion, and a guest out of a boat, each in its own
/// state.
#[test]
fn a_mob_spear_unseats_from_a_cushion_and_a_guest_from_a_boat() {
    let ahead = [0.5, G, 2.0];
    let mut p = world("m13-uncushion");
    run(&mut p, "summon minecraft:cushion 0.5 -60 2.0 {color:\"red\"}");
    let is_cushion = |n: &Nbt| n.get("id").and_then(Nbt::as_str) == Some("minecraft:cushion");
    let cushion = p.s.entities.values().flatten().find(|(_, n)| is_cushion(n)).map(|(id, _)| *id).expect("cushion");
    p.s.pos = ahead;
    assert!(p.s.deco_interact(cushion, 0, [0.0; 3], false) && p.s.deco.seat.is_some(), "setup: seated");
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
    m.pitch = 15.0; // seated low
    p.s.mobs.rec.vib.log.clear();
    p.s.spear_use_tick(&mut m);
    assert_eq!(p.s.deco.seat, None, "off the cushion");
    assert_eq!(ride_events(&mut p), [(false, ahead, p.s.player_id)]);

    let mut p = world("m13-unboat-guest");
    let _packets = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", ahead);
    let mut boat = boat_at(900_960, ahead);
    assert!(p.s.as_player(Some(0), |s| s.player_start_riding_cart(&mut boat)), "setup: the guest boards");
    p.s.cart_add(boat);
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
    m.pitch = 15.0; // seated low
    p.s.spear_use_tick(&mut m);
    let seat = p.s.as_player(Some(0), |s| s.pcart.vehicle);
    assert_eq!(seat, None, "the guest out of the boat");
    assert!(p.s.cart_ref(900_960).expect("boat").passengers.is_empty());
    p.s.lan_close();
}

// ---------- What the client of a player taken off its vehicle is told ----------

/// What moves a client's own player, among the packets it gets.
#[derive(Debug)]
enum Told {
    Riders(i32, Vec<i32>),
    Put(PlayerPosition),
    Push([f64; 3]),
}

/// What `events` told the host's client, `me` being the host.
fn told_to_host(events: Vec<Event>, me: i32) -> Vec<Told> {
    let told = |e| match e {
        Event::Entity(EntityEvent::Passengers { vehicle, passengers }) => Some(Told::Riders(vehicle, passengers)),
        Event::Entity(EntityEvent::Motion { id, velocity }) if id == me => Some(Told::Push(velocity)),
        Event::Teleport(t) => Some(Told::Put(t)),
        _ => None,
    };
    events.into_iter().filter_map(told).collect()
}

/// The same for the guest `me`, from its packets read back by the client's decoders.
fn told_to_guest(p: &Probe, packets: &Receiver<Vec<u8>>, me: i32) -> Vec<Told> {
    use rc_packets::{entity, play};
    let ids = *p.s.peer.ids();
    let told = |b: Vec<u8>| {
        let mut r = rc_proto::Reader::new(&b);
        let id = rc_proto::varint::read_varint(&mut r).expect("packet id");
        if id == ids.set_passengers {
            let (vehicle, riders) = entity::read_passengers(&mut r).expect("passengers");
            Some(Told::Riders(vehicle, riders))
        } else if id == ids.set_entity_motion {
            let (id, velocity) = entity::read_motion(&mut r).expect("motion");
            (id == me).then_some(Told::Push(velocity))
        } else if id == ids.player_position {
            Some(Told::Put(play::read_player_position(&mut r).expect("position")))
        } else {
            None
        }
    };
    packets.try_iter().filter_map(told).collect()
}

/// A client seated on `vehicle` that goes through `told`, at the worst pace: it ticks between any
/// two packets, which stops a seated player, and it ignores where it is put while seated. Returns
/// where it stands and how fast it goes; `None` still seated or never put anywhere.
fn seen_by_the_client(told: &[Told], vehicle: i32, me: i32) -> Option<([f64; 3], [f64; 3])> {
    let (mut seated, mut at, mut velocity) = (true, None, [0.0; 3]);
    for t in told {
        match t {
            Told::Riders(v, riders) if *v == vehicle => seated = riders.contains(&me),
            Told::Riders(..) => {}
            Told::Push(v) => velocity = *v,
            Told::Put(_) if seated => {}
            Told::Put(t) => {
                assert_eq!(t.relative, rel::DELTA | rel::ROTATION, "velocity and view kept: {told:?}");
                assert_eq!((t.delta, t.yaw, t.pitch), ([0.0; 3], 0.0, 0.0));
                at = Some(t.pos);
            }
        }
        if seated {
            velocity = [0.0; 3];
        }
    }
    at.filter(|_| !seated).map(|at| (at, velocity))
}

/// Seats the installed player on a new horse, boat or cushion at `at`; returns the vehicle.
fn seat_on(p: &mut Probe, who: Option<usize>, what: &str, at: [f64; 3]) -> i32 {
    match what {
        "horse" => {
            let mut horse = mob(p, Kind::Horse, at);
            assert!(p.s.as_player(who, |s| s.player_start_riding(&mut horse)), "setup: on the horse");
            add(p, horse)
        }
        "boat" => {
            let mut boat = boat_at(900_970, at);
            assert!(p.s.as_player(who, |s| s.player_start_riding_cart(&mut boat)), "setup: in the boat");
            p.s.cart_add(boat);
            900_970
        }
        _ => {
            run(p, &format!("summon minecraft:cushion {} {} {} {{color:\"red\"}}", at[0], at[1], at[2]));
            let is_cushion = |n: &Nbt| n.get("id").and_then(Nbt::as_str) == Some("minecraft:cushion");
            let id = p.s.entities.values().flatten().find(|(_, n)| is_cushion(n)).map(|(id, _)| *id).expect("cushion");
            let sits = |s: &mut Server| s.deco_interact(id, 0, [0.0; 3], false) && s.deco.seat == Some(id);
            assert!(p.s.as_player(who, sits), "setup: on the cushion");
            id
        }
    }
}

/// A player, host or guest, taken off a horse, a boat or a cushion by the spear of a mob: its client
/// is told first that it is no longer seated, then where it stands, its velocity and its view kept.
/// Fails on the code before: the client, told of the seat at the end of the tick, ignored the spot,
/// and the cushion's teleport stopped it. The push of the charge does not outlive the seat
/// (ECART-CP-09): the spot restarts the velocity the server holds, as in the game.
#[test]
fn the_client_of_an_unseated_player_lands_beside() {
    let ahead = [0.5, G, 2.0];
    for what in ["horse", "boat", "cushion"] {
        for who in [None, Some(0)] {
            let mut p = world(&format!("m13-told-{what}-{}", who.is_some()));
            let guest = who.map(|_| crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", ahead));
            if who.is_none() {
                p.s.pos = ahead;
            }
            let vehicle = seat_on(&mut p, who, what, ahead);
            let me = p.s.as_player(who, |s| {
                s.teleport = None;
                s.player_id
            });
            let seat = p.s.as_player(who, |s| s.pos);
            let _ = p.take_events();
            if let Some((packets, _)) = &guest {
                while packets.try_recv().is_ok() {}
            }
            let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
            m.pitch = if what == "horse" { 0.0 } else { 15.0 }; // seated low
            p.s.spear_use_tick(&mut m);
            // The player's own tick, then the tracking of the next one, which sends the velocity.
            p.s.as_player(who, |s| s.player_velocity_tick());
            p.s.send_requested_velocities();

            let told = match &guest {
                Some((packets, _)) => told_to_guest(&p, packets, me),
                None => told_to_host(p.take_events(), me),
            };
            let (pos, velocity) = p.s.as_player(who, |s| (s.pos, s.mobs.player_vel));
            let quantized = crate::mobs::track::lp_quantize(velocity);
            let place = format!("{what}, guest {}: {told:?}", who.is_some());
            assert_eq!((quantized[0], quantized[2]), (0.0, 0.0), "pushed all the same, {place}");
            assert_ne!(pos, seat, "setup: set down elsewhere, {place}");
            let seen = seen_by_the_client(&told, vehicle, me);
            let (at, speed) = seen.unwrap_or_else(|| panic!("still seated or never set down, {place}"));
            assert_eq!(at, pos, "{place}");
            for i in 0..3 {
                assert!((speed[i] - quantized[i]).abs() < 1.0e-4, "{speed:?} instead of {quantized:?}, {place}");
            }
            if who.is_some() {
                p.s.lan_close();
            }
        }
    }
}

/// A data pack that puts the player in the tag of what no item dismounts keeps it on its horse. Fails
/// on the code before (the tag was read for mobs only).
#[test]
fn a_player_in_the_tag_stays_on_its_horse() {
    let mut p = world("m13-tag");
    let ahead = [0.5, G, 2.0];
    p.s.pos = ahead;
    let horse = seat_on(&mut p, None, "horse", ahead);
    let types = p.s.data.registry("minecraft:entity_type").expect("types");
    let player = types.entries.iter().position(|n| n == "minecraft:player").expect("player") as i32;
    let tags = p.s.regs.tags.iter_mut().find(|(r, _)| r == "minecraft:entity_type").expect("entity tags");
    let name = "minecraft:cannot_be_dismounted_by_item_usage";
    tags.1.iter_mut().find(|(n, _)| n == name).expect("tag").1.push(player);
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.5);
    let full = p.s.life.vit.health;
    p.s.spear_use_tick(&mut m);
    assert!(p.s.life.vit.health < full, "setup: out of reach");
    assert_eq!(p.s.player_vehicle_id(), Some(horse));
}

/// A teleport off a vehicle (a command, a pearl, a portal) tells the client first that it is no
/// longer seated. Fails on the code before for a horse and a boat (the client stayed there).
#[test]
fn a_teleport_reaches_a_seated_client() {
    for what in ["horse", "boat", "cushion"] {
        let mut p = world(&format!("m13-tp-{what}"));
        let ahead = [0.5, G, 2.0];
        p.s.pos = ahead;
        let vehicle = seat_on(&mut p, None, what, ahead);
        let me = p.s.player_id;
        let _ = p.take_events();
        let told = told_to_host(run(&mut p, "tp @p 4.5 -60 4.5"), me);
        let off = told.iter().position(|t| matches!(t, Told::Riders(v, l) if *v == vehicle && l.is_empty()));
        let put = told.iter().position(|t| matches!(t, Told::Put(t) if t.pos == [4.5, G, 4.5]));
        assert!(off.is_some() && put.is_some() && off < put, "{what}: {told:?}");
    }
}

/// The riders of a boat that is removed get off from the first to the last, and the one of a cushion
/// is told off it before the cushion goes, with the event. Fails on the code before (the last one
/// first; no event).
#[test]
fn a_vehicle_that_goes_sets_its_riders_down_in_order() {
    let mut p = world("m13-gone");
    let at = [4.5, G, 4.5];
    let mut boat = boat_at(900_980, at);
    let [first, second] = [(); 2].map(|()| spawn(&mut p, Kind::Villager, at));
    for id in [first, second] {
        with_mob(&mut p, id, |s, r| assert!(s.cart_mob_start_riding(&mut boat, r), "setup: in the boat"));
    }
    p.s.mobs.rec.vib.log.clear();
    p.s.cart_release_passengers(&boat);
    assert_eq!(ride_events(&mut p), [(false, at, first), (false, at, second)]);

    let me = p.s.player_id;
    p.s.pos = at;
    let cushion = seat_on(&mut p, None, "cushion", at);
    p.s.mobs.rec.vib.log.clear();
    let _ = p.take_events();
    p.s.deco_remove(cushion);
    assert_eq!(ride_events(&mut p), [(false, at, me)]);
    let order: Vec<&str> = p
        .take_events()
        .iter()
        .filter_map(|e| match e {
            Event::Entity(EntityEvent::Passengers { vehicle, passengers }) if *vehicle == cushion => {
                assert!(passengers.is_empty());
                Some("off")
            }
            Event::Teleport(t) => {
                assert_eq!(t.relative, rel::DELTA | rel::ROTATION);
                Some("set down")
            }
            Event::Entity(EntityEvent::Remove(ids)) if ids.contains(&cushion) => Some("gone"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["off", "set down", "gone"]);
}

/// A dead player leaves its boat when it is removed from the world, 20 ticks after its death, and
/// frees the seat; its client is told while it still knows the boat. Fails on the code before (the
/// seat stayed taken until the respawn).
#[test]
fn a_dead_player_frees_its_seat_when_it_is_removed() {
    let mut p = world("m13-dead");
    let at = [4.5, G, 4.5];
    p.s.pos = at;
    let boat = seat_on(&mut p, None, "boat", at);
    p.s.life.vit.health = 0.0;
    p.s.life.vit.dead = true;
    p.s.life.vit.death_time = 0;
    let _ = p.take_events();
    for _ in 0..19 {
        p.s.vitals_tick();
    }
    assert_eq!(p.s.cart_ref(boat).expect("boat").passengers.len(), 1, "dead in the boat");
    let me = p.s.player_id;
    assert!(told_to_host(p.take_events(), me).iter().all(|t| !matches!(t, Told::Riders(..))));
    p.s.vitals_tick();
    assert_eq!(p.s.life.vit.death_time, 20);
    assert!(p.s.cart_ref(boat).expect("boat").passengers.is_empty(), "the seat is free");
    assert_eq!(p.s.pcart.vehicle, None);
    let told = told_to_host(p.take_events(), me);
    assert!(told.iter().any(|t| matches!(t, Told::Riders(v, l) if *v == boat && l.is_empty())), "{told:?}");
}

// ---------- What the spear touches, and how hard ----------

/// The carrier of a spear goal turns its body toward the target at once, by 30 degrees at most a
/// tick. Fails on the code before (only its head followed).
#[test]
fn the_spear_goal_turns_the_body_at_once() {
    let mut p = world("m13-turn");
    let target = spawn(&mut p, Kind::Villager, [8.5, G, 0.5]);
    let mut m = mob(&mut p, Kind::Zombie, CARRIER);
    m.equipment[0] = stack("minecraft:iron_spear");
    m.target = Some(Ent::Mob(target));
    let mut goal = crate::mobs::piglins::spear::SpearGoal::new();
    p.s.spear_goal_start(&mut goal, &mut m);
    (m.yaw, m.pitch) = (0.0, 0.0);
    p.s.spear_goal_tick(&mut goal, &mut m);
    assert_eq!(m.yaw, -30.0, "the target is to the east");
}

/// A rider moves at the speed of its root vehicle, and a mount steered by a player at the speed that
/// player's client sent: a target fleeing as fast as the charge takes no damage. Fails on the code
/// before (the rider's own speed was read, that of a passenger set in its seat).
#[test]
fn a_rider_moves_at_the_speed_of_its_mount() {
    let mut p = world("m13-speeds");
    let ahead = [0.5, G, 2.5];
    let rider = spawn(&mut p, Kind::Villager, ahead);
    let horse = on_a_horse(&mut p, rider, ahead);
    p.s.mobs.get_mut(horse).expect("horse").pig.known_speed = [0.0, 0.0, 0.2];
    p.s.mobs.get_mut(rider).expect("rider").pig.known_speed = [0.0, 0.0, -0.4];
    assert_eq!(p.s.mob_known_speed(p.s.mob_ref(rider).expect("rider")), [0.0, 0.0, 0.2]);
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.2);
    let full = health(&p, rider);
    p.s.spear_use_tick(&mut m);
    assert!(m.pig.stabbed.iter().any(|&(id, _)| id == rider), "setup: out of reach");
    assert_eq!(health(&p, rider), full, "no faster than its target");

    // The carrier on a mount: the mount's speed.
    let camel = spawn(&mut p, Kind::CamelHusk, [8.5, G, 8.5]);
    with_mob(&mut p, camel, |s, c| assert!(s.mob_start_riding(&mut m, c, true), "setup: not mounted"));
    p.s.mobs.get_mut(camel).expect("camel").pig.known_speed = [0.0, 0.0, 0.5];
    assert_eq!(p.s.mob_known_speed(&m), [0.0, 0.0, 0.5]);

    // A mount the player steers.
    let mut steered = mob(&mut p, Kind::Horse, [4.5, G, 4.5]);
    steered.mount.set_flag(crate::mobs::mounts::FLAG_TAME, true);
    steered.equipment[crate::mobs::mounts::SADDLE] = stack("minecraft:saddle");
    steered.pig.known_speed = [0.1; 3];
    assert_eq!(p.s.mob_known_speed(&steered), [0.1; 3], "nobody on it");
    steered.mount.passengers.push(Passenger::Player(p.s.player_id));
    p.s.proj_player.known_move = [0.0, 0.0, 0.7];
    assert_eq!(p.s.mob_known_speed(&steered), [0.0, 0.0, 0.7]);
}

/// The tip passes through an invulnerable mob, hits a sulfur cube about to blow up all the same, and
/// stops at the world border. Fails on the code before (both ways around).
#[test]
fn what_the_spear_of_a_mob_touches() {
    let mut p = world("m13-targets");
    let ahead = [0.5, G, 2.0];
    let target = spawn(&mut p, Kind::Villager, ahead);
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.1);
    let mut touched = |p: &mut Probe, pitch: f32| {
        lower(p, &mut m);
        m.pitch = pitch;
        p.s.spear_use_tick(&mut m);
        m.pig.stabbed.iter().map(|&(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!(touched(&mut p, 0.0), [target]);
    p.s.mobs.get_mut(target).expect("villager").invulnerable = true;
    assert_eq!(touched(&mut p, 0.0), [0i32; 0], "an invulnerable target");
    p.s.mobs.get_mut(target).expect("villager").invulnerable = false;

    // The border at z = 1.2, between the zombie and its target.
    run(&mut p, "worldborder center 0 -3.8");
    run(&mut p, "worldborder set 10");
    assert_eq!(touched(&mut p, 0.0), [0i32; 0], "a target past the world border");
    run(&mut p, "worldborder set 1000");
    assert_eq!(touched(&mut p, 0.0), [target]);

    run(&mut p, "kill @e[type=minecraft:villager]");
    let mut cube = mob(&mut p, Kind::SulfurCube, ahead);
    cube.invulnerable = true;
    cube.cube.fuse = 40;
    let cube = add(&mut p, cube);
    assert!(p.s.mob_ref(cube).expect("cube").is_primed());
    assert_eq!(touched(&mut p, 40.0), [cube], "a primed sulfur cube");
}

/// Any item with a `kinetic_weapon` component is a spear, with its own settings: no condition for
/// what it leaves out, its contact cooldown, a damage type of its own or the mob's. The same
/// component taken off an iron spear leaves a stick. Fails on the code before (a list of the seven
/// spears).
#[test]
fn any_item_with_the_component_is_a_spear() {
    let mut p = world("m13-component");
    let ahead = [0.5, G, 2.0];
    let target = spawn(&mut p, Kind::Villager, ahead);
    let horse = on_a_horse(&mut p, target, ahead);
    let mut stick = stack("minecraft:stick").expect("stick");
    let damage = compound(vec![("max_duration_ticks", Nbt::Int(300))]);
    let weapon = compound(vec![
        ("contact_cooldown_ticks", Nbt::Int(3)),
        ("damage_multiplier", Nbt::Float(0.15)),
        ("damage_conditions", damage),
    ]);
    crate::items::set_component(&mut stick, "minecraft:kinetic_weapon", weapon);
    let mut m = charger(&mut p, Some(stick), 0.5);
    // Within reach of the horse as of its rider: a stick has the mob's own reach.
    let (full, now) = (health(&p, target), p.s.time);
    p.s.spear_use_tick(&mut m);
    // The base attack damage of a zombie (3) and 10 blocks per second × 0.15, rounded down.
    assert_eq!(full - health(&p, target), 4.0);
    assert_eq!(p.s.mob_ref(target).expect("villager").mount.vehicle, Some(horse), "it does not dismount");
    let last = |m: &Mob| m.pig.stabbed.iter().find(|&&(id, _)| id == target).map(|&(_, t)| t - now);
    p.s.time = now + 2;
    p.s.spear_use_tick(&mut m);
    assert_eq!(last(&m), Some(0), "within the cooldown");
    p.s.time = now + 3;
    p.s.spear_use_tick(&mut m);
    assert_eq!(last(&m), Some(3), "after it");

    let mut spear = stack("minecraft:iron_spear").expect("spear");
    crate::items::set_component(&mut spear, "!minecraft:kinetic_weapon", compound(Vec::new()));
    m.equipment[0] = Some(spear);
    assert!(p.s.mob_kinetic(&m, 0).is_none() && !p.s.mob_holds_kinetic(&m), "the component taken off");
}

/// The spear of a mob hits every player it touches, not only the one the server deals with. Fails on
/// the code before (the others untouched).
#[test]
fn a_mob_spear_touches_the_guests_too() {
    let mut p = world("m13-guests");
    let ahead = [0.5, G, 2.0];
    let _packets = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", ahead);
    let guest_health = |p: &Probe| {
        let guest = &p.s.lan.as_ref().expect("open game").guests[0];
        guest.ctx.as_ref().expect("guest").vit.health
    };
    let full = guest_health(&p);
    let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.1);
    p.s.spear_use_tick(&mut m);
    assert!(guest_health(&p) < full, "the guest untouched");
    p.s.lan_close();
}

/// The Ender dragon is touched by its parts only: its own large box is no target. The code before hit
/// that box.
#[test]
fn a_mob_spear_touches_the_dragon_by_its_parts() {
    use crate::mobs::end::dragon::HEAD;
    let mut p = world("m13-dragon");
    let ahead = [0.5, G, 2.0];
    for (part_at, touched) in [([60.5, G, 60.5], false), ([0.5, G + 1.0, 2.0], true)] {
        let mut dragon = mob(&mut p, Kind::EnderDragon, ahead);
        let parts = &mut dragon.end.dragon.as_mut().expect("dragon").parts;
        *parts = [[60.5, G, 60.5]; 8];
        parts[HEAD] = part_at;
        let id = add(&mut p, dragon);
        let mut m = charger(&mut p, stack("minecraft:iron_spear"), 0.1);
        p.s.spear_use_tick(&mut m);
        assert_eq!(m.pig.stabbed.iter().any(|&(o, _)| o == id), touched, "head at {part_at:?}");
        p.s.mobs.get_mut(id).expect("dragon").removed = true;
    }
}

/// Items a command changed: a potion of saturation does nothing to the creature that drinks it, a
/// drawn bow is never eaten, a crossbow with the spear's component is used as a spear and never
/// loads. Fails on the code before (healed, eaten, loaded).
#[test]
fn items_changed_by_a_command_keep_their_rules() {
    let mut p = world("m13-odd-items");
    let mut m = mob(&mut p, Kind::WanderingTrader, CARRIER);
    let mut potion = stack("minecraft:potion").expect("potion");
    let effects = Nbt::List(vec![compound(vec![("id", Nbt::String("minecraft:saturation".into()))])]);
    let contents = compound(vec![("custom_effects", effects)]);
    crate::items::set_component(&mut potion, "minecraft:potion_contents", contents);
    m.equipment[0] = Some(potion);
    m.health = 5.0;
    p.s.mob_consume(&mut m, 0);
    assert_eq!((m.health, m.x.effects.len()), (5.0, 0), "saturation");
    assert_eq!(m.equipment[0].as_ref().map(|s| s.id.as_str()), Some("minecraft:glass_bottle"), "drunk");

    let mut z = mob(&mut p, Kind::Zombie, CARRIER);
    let mut bow = stack("minecraft:bow").expect("bow");
    let quick = compound(vec![("consume_seconds", Nbt::Float(0.1))]);
    crate::items::set_component(&mut bow, "minecraft:consumable", quick);
    z.equipment[0] = Some(bow);
    p.s.mob_start_using(&mut z, 0);
    for _ in 0..5 {
        p.s.mob_use_tick(&mut z);
    }
    assert_eq!((z.use_ticks, z.equipment[0].is_some()), (5, true), "the bow still drawn");

    let mut m = mob(&mut p, Kind::Pillager, CARRIER);
    let mut crossbow = stack("minecraft:crossbow").expect("crossbow");
    crate::items::set_component(&mut crossbow, "minecraft:kinetic_weapon", compound(Vec::new()));
    m.equipment[0] = Some(crossbow);
    let target = spawn(&mut p, Kind::Villager, [0.5, G, 2.0]);
    p.s.mob_start_using(&mut m, 0);
    for _ in 0..40 {
        p.s.mob_use_tick(&mut m);
    }
    assert!(m.pig.stabbed.iter().any(|&(id, _)| id == target), "its tip touches");
    let held = m.equipment[0].as_ref().expect("crossbow");
    assert!(crate::items::component(held, "minecraft:charged_projectiles").is_none(), "never loaded");
}
