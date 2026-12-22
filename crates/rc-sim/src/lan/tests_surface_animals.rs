//! Surface animals (bat, polar bear, parrot, mooshroom, turtle) with the players around them, on
//! a generated world: a resting bat woken by any player, a bear's anger kept on whom it names,
//! cubs and foxes, parrots let off the shoulders, shears given to the loot table, growth at the
//! first tick.

use rc_proto::nbt::Nbt;

use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, hold_one, host_ready, join, open, publish, server_tick};
use crate::mobs::goals::{Goal, Who};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::mobs::surface::{bat, mooshroom, parrot};
use crate::nbtio;

/// A world open to one guest: the host at `host`, the guest at `guest_at`, both ready.
fn host_and_guest(tag: &str, host: [f64; 3], guest_at: [f64; 3]) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, host);
    guest_ready(&mut t, guest_at);
    (t, g)
}

/// The host alone, at `host`, ready.
fn alone(tag: &str, host: [f64; 3]) -> T {
    let mut t = open(tag);
    host_ready(&mut t, host);
    t
}

fn guest(t: &T) -> &super::ctx::PlayerCtx {
    t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap()
}

fn guest_mut(t: &mut T) -> &mut super::ctx::PlayerCtx {
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap()
}

fn spawn(t: &mut T, kind: Kind, pos: [f64; 3]) -> i32 {
    let m = t.s.new_mob(kind, pos, 0.0);
    let id = m.id;
    t.s.add_mob(m);
    id
}

fn mob(t: &T, id: i32) -> &Mob {
    t.s.mob_ref(id).expect("mob")
}

/// Mob `id` read back from its save with `fields` written over it.
fn read_back(t: &mut T, id: i32, fields: &[(&str, Nbt)]) {
    let i = t.s.mob_index(id).expect("mob");
    let m = t.s.mobs.list.get_mut(i).expect("mob");
    let mut e = m.save();
    for (key, value) in fields {
        nbtio::set(&mut e, key, value.clone());
    }
    m.load(&e);
}

/// Mob `id` read back from a save in which it is angry at the player or mob `uuid` for 30 s.
fn read_back_angry_at(t: &mut T, id: i32, uuid: u128) {
    let end = t.s.time + 600;
    read_back(t, id, &[("angry_at", nbtio::uuid_nbt(uuid)), ("anger_end_time", Nbt::Long(end))]);
}

/// The UUID mob `id` would be saved as angry at.
fn saved_angry_at(t: &T, id: i32) -> Option<u128> {
    nbtio::uuid(mob(t, id).save().get("angry_at"))
}

fn guest_hits(t: &mut T, id: i32) {
    t.s.as_guest(0, |sv| {
        sv.mobs.attack_ticker = 100;
        sv.player_attack(id);
    });
}

/// Items on the ground, by name.
fn dropped(t: &T) -> Vec<String> {
    t.s.life.drops.iter().filter(|d| !d.is_removed()).map(|d| d.stack.id.clone()).collect()
}

/// A bat resting under a block, the host 8 blocks away: a guest 2 blocks from it wakes it up, not
/// a spectator nor a guest as far as the host. The bat is not bound to that guest and the host
/// is the player installed again. Fails on the code before (the host alone was looked at).
#[test]
fn a_guest_nearby_wakes_a_resting_bat() {
    let (mut t, _g) = host_and_guest("bat-guest", feet([-6, FLOOR + 1, -6]), feet([6, FLOOR + 1, 6]));
    let stone = t.s.default_state("minecraft:stone");
    t.s.set_block([0, FLOOR + 3, 0], stone, 2);
    let mut b = t.s.new_mob(Kind::Bat, feet([0, FLOOR + 2, 0]), 0.0);
    let host = t.s.player_id;
    let asleep = |t: &mut T, b: &mut Mob| {
        b.sight.clear();
        bat::custom_ai_step(&mut t.s, b);
        b.surf.bat_flags & 1 != 0
    };
    assert!(asleep(&mut t, &mut b), "both players are far away");
    guest_mut(&mut t).pos = feet([2, FLOOR + 1, 0]);
    guest_mut(&mut t).game_mode = 3;
    assert!(asleep(&mut t, &mut b), "a spectator goes unnoticed");
    guest_mut(&mut t).game_mode = 0;
    assert!(!asleep(&mut t, &mut b), "the guest 2 blocks away did not wake it");
    assert_eq!((b.bound_player(), t.s.player_id), (None, host), "only noticed");
}

/// A bear read back angry at a fox goes for that fox at its first tick, and is saved angry at it
/// still. Fails on the code before (the saved UUID was taken for the player's).
#[test]
fn a_reloaded_bear_goes_for_the_mob_it_is_angry_at() {
    let mut t = alone("bear-angry-fox", feet([0, FLOOR + 1, -3]));
    let fox = spawn(&mut t, Kind::Fox, feet([0, FLOOR + 1, 4]));
    let fox_uuid = mob(&t, fox).uuid;
    let bear = spawn(&mut t, Kind::PolarBear, feet([0, FLOOR + 1, 0]));
    read_back_angry_at(&mut t, bear, fox_uuid);
    server_tick(&mut t);
    let b = mob(&t, bear);
    assert_eq!((b.target, b.anger_target), (Some(Ent::Mob(fox)), Some(Ent::Mob(fox))), "the fox is its target");
    assert_eq!(saved_angry_at(&t, bear), Some(fox_uuid));
}

/// A bear read back angry at someone who is not in the world leaves the player next to it alone,
/// under the universal anger rule too (that anger is at somebody), and stays saved angry at the
/// absent one. Fails on the code before (it went for the player).
#[test]
fn a_reloaded_bear_leaves_the_player_alone_when_angry_at_someone_absent() {
    let mut t = alone("bear-angry-absent", feet([0, FLOOR + 1, -3]));
    let bear = spawn(&mut t, Kind::PolarBear, feet([0, FLOOR + 1, 0]));
    for universal in [0, 1] {
        nbtio::set(&mut t.s.rules, "minecraft:universal_anger", Nbt::Byte(universal));
        read_back_angry_at(&mut t, bear, 0x1234);
        for _ in 0..60 {
            server_tick(&mut t);
            assert_eq!(mob(&t, bear).target, None, "universal anger {universal}: the player is not whom it hates");
        }
        assert_eq!(
            saved_angry_at(&t, bear),
            Some(0x1234),
            "universal anger {universal}: still angry at the absent one"
        );
    }
}

/// A bear read back angry at the guest, the host nearer: it goes for the guest. Fails on the code
/// before (it went for the host).
#[test]
fn a_reloaded_bear_goes_for_the_guest_it_is_angry_at() {
    let (mut t, _g) = host_and_guest("bear-angry-guest", feet([0, FLOOR + 1, -3]), feet([0, FLOOR + 1, 5]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let bear = spawn(&mut t, Kind::PolarBear, feet([0, FLOOR + 1, 0]));
    read_back_angry_at(&mut t, bear, guest_uuid);
    server_tick(&mut t);
    let b = mob(&t, bear);
    assert_eq!((b.target, b.bound_player()), (Some(Ent::Player), Some(guest_id)), "the guest is its target");
    assert_eq!(saved_angry_at(&t, bear), Some(guest_uuid));
}

/// A bear fighting the host is hit by the guest and turns on them: its anger names the guest from
/// then on. Fails on the code before (both targets being "the player", the host's UUID stayed).
#[test]
fn a_bear_turning_on_the_guest_is_angry_at_the_guest() {
    let (mut t, _g) = host_and_guest("bear-turns", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let (host_uuid, guest_uuid, guest_id) = (t.s.uuid, guest(&t).uuid, guest(&t).player_id);
    let bear = spawn(&mut t, Kind::PolarBear, feet([0, FLOOR + 1, 0]));
    // A hit at a mob's very first tick carries the stamp its retaliation starts from.
    let live = |t: &mut T, ticks: u32| {
        for _ in 0..ticks {
            t.s.life.vit.health = 20.0;
            guest_mut(t).vit.health = 20.0;
            server_tick(t);
        }
    };
    live(&mut t, 5);
    t.s.mobs.attack_ticker = 100;
    t.s.player_attack(bear);
    live(&mut t, 4);
    assert_eq!(
        (mob(&t, bear).target, saved_angry_at(&t, bear)),
        (Some(Ent::Player), Some(host_uuid)),
        "the host first"
    );
    // Past the time a hurt mob takes no second hit.
    live(&mut t, 20);
    guest_hits(&mut t, bear);
    live(&mut t, 4);
    let b = mob(&t, bear);
    assert_eq!((b.target, b.bound_player()), (Some(Ent::Player), Some(guest_id)), "it turned on the guest");
    assert_eq!(saved_angry_at(&t, bear), Some(guest_uuid), "its anger still names the host");
}

/// An adult bear picks a fox in sight as its prey, a cub does not. Fails on the code before (the
/// cub hunted too).
#[test]
fn a_bear_cub_does_not_hunt_foxes() {
    let mut t = alone("cub-fox", feet([-6, FLOOR + 1, -6]));
    let fox = spawn(&mut t, Kind::Fox, feet([3, FLOOR + 1, 0]));
    let mut bear = t.s.new_mob(Kind::PolarBear, feet([0, FLOOR + 1, 0]), 0.0);
    let hunt = bear.targets.goals.iter().find(|w| matches!(w.goal, Goal::Nearest { who: Who::Fox, .. }));
    let mut hunt = hunt.expect("hunting objective").goal.clone();
    // Tried at every call instead of now and then.
    if let Goal::Nearest { interval, .. } = &mut hunt {
        *interval = 0;
    }
    bear.age = -24000;
    assert!(!t.s.goal_can_use(&mut hunt, &mut bear), "the cub hunts");
    bear.age = 0;
    assert!(t.s.goal_can_use(&mut hunt, &mut bear), "the adult does not hunt");
    assert!(matches!(hunt, Goal::Nearest { target: Some(Ent::Mob(id)), .. } if id == fox));
}

/// A tamed parrot of the host's, on its shoulder for 30 ticks; returns its number of objectives.
fn perch(t: &mut T) -> usize {
    let mut p = t.s.new_mob(Kind::Parrot, t.s.pos, 0.0);
    p.variant = 2;
    p.tame = true;
    p.owner = Some(t.s.uuid);
    t.s.on_ground = true;
    assert!(parrot::set_on_shoulder(&mut t.s, &mut p), "refused on the shoulder");
    t.s.time += 30;
    p.goals.goals.len()
}

/// A parrot let off the shoulder keeps its data and has each of its objectives once. Fails on the
/// code before (each one was there twice: two tries to wander per tick).
#[test]
fn a_parrot_off_the_shoulder_has_its_objectives_once() {
    let mut t = alone("parrot-off", feet([0, FLOOR + 1, 0]));
    let objectives = perch(&mut t);
    parrot::remove_from_shoulders(&mut t.s);
    let p = t.s.mobs.of_kind(Kind::Parrot).next().expect("parrot back in the world");
    assert_eq!((p.variant, p.tame, p.owner), (2, true, Some(t.s.uuid)));
    assert_eq!(p.goals.goals.len(), objectives, "objectives registered twice");
    assert!(t.s.mobs.shoulder.iter().all(Option::is_none), "still on the shoulder");
}

/// The impulse of a trident lets the parrots off at once, unless they sat down a moment ago (20
/// ticks, like every other reason). Fails on the code before (nothing looked at them).
#[test]
fn a_spin_attack_lets_the_parrots_off() {
    for (sitting, stays) in [(30, false), (20, true)] {
        let mut t = alone(&format!("parrot-spin-{sitting}"), feet([0, FLOOR + 1, 0]));
        perch(&mut t);
        t.s.time += sitting - 30;
        // In water: the impulse needs it. No tick follows, so the water is not what lets them off.
        let water = t.s.default_state("minecraft:water");
        t.s.set_block([0, FLOOR + 1, 0], water, 2);
        let slot = hold_one(&mut t.s, "minecraft:trident");
        let riptide = Nbt::Compound(vec![("minecraft:riptide".into(), Nbt::Int(1))]);
        crate::items::set_component(t.s.slots[slot].as_mut().unwrap(), "minecraft:enchantments", riptide);
        t.s.life.vit.using = Some((0, 72000 - 20));
        t.s.life.vit.use_item = "minecraft:trident".into();
        assert!(t.s.proj_release(), "trident not released");
        assert_eq!(t.s.proj_player.spin, 20, "no impulse");
        let perched = t.s.mobs.shoulder[0].is_some();
        assert_eq!(perched, stays, "after {sitting} ticks on the shoulder");
        assert_eq!(t.s.mobs.of_kind(Kind::Parrot).count(), usize::from(!stays));
    }
}

/// The shearing table of a mooshroom gets the shears: a pack's condition on them holds. Fails on
/// the code before (no tool in the context: nothing dropped).
#[test]
fn shearing_a_mooshroom_gives_the_shears_to_the_loot_table() {
    let mut t = alone("mooshroom-tool", feet([0, FLOOR + 1, 0]));
    t.s.life.pack.insert_test_file(
        "loot_table/shearing/mooshroom",
        r#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond"}],
            "condition":{"type":"minecraft:match_tool","predicate":{"items":"minecraft:shears"}}}]}"#,
    );
    let slot = hold_one(&mut t.s, "minecraft:shears");
    let mut m = t.s.new_mob(Kind::Mooshroom, feet([2, FLOOR + 1, 0]), 0.0);
    assert_eq!(mooshroom::interact(&mut t.s, &mut m, slot, "minecraft:shears"), Some(true));
    assert_eq!(dropped(&t), ["minecraft:diamond"]);
}

/// A baby turtle read back one tick from growing up drops its scute at its first tick; one read
/// back grown up drops nothing. Fails on the code before (the tick had already aged it when its
/// state was first noted).
#[test]
fn a_turtle_growing_up_at_its_first_tick_drops_its_scute() {
    for (age, scutes) in [(-1, 1), (0, 0)] {
        let mut t = alone(&format!("turtle-grows{age}"), feet([-6, FLOOR + 1, -6]));
        let turtle = spawn(&mut t, Kind::Turtle, feet([4, FLOOR + 1, 4]));
        read_back(&mut t, turtle, &[("Age", Nbt::Int(age))]);
        for _ in 0..3 {
            server_tick(&mut t);
        }
        assert_eq!(mob(&t, turtle).age, 0);
        let n = dropped(&t).iter().filter(|id| *id == "minecraft:turtle_scute").count();
        assert_eq!(n, scutes, "read back at age {age}");
    }
}
