//! Tests of mounts (F04): attribute draws, inheritance, info sheets, NBT.

use super::super::jrand::JRand;
use super::super::species::Kind;
use super::super::tests_spawn_paths::add_guest_with_packets;
use super::*;
use crate::blocks::probe::Probe;
use crate::lan::ctx::PlayerCtx;
use crate::other_dimension_send_tests::{new_world, run};

#[test]
fn ranges_match_the_game() {
    let (hl, hh) = health_range();
    assert_eq!((hl, hh), (15.0, 30.0));
    let (jl, jh) = jump_range();
    assert!((jl - 0.4).abs() < 1e-6 && (jh - 1.0).abs() < 1e-6);
    let (sl, sh) = speed_range();
    assert!((sl - 0.1125).abs() < 1e-6 && (sh - 0.3375).abs() < 1e-6);
}

/// Two parents at a bound: about half the draws go past it and come back inside by as much
/// (neither kept beyond it nor stopped on it).
#[test]
fn offspring_stays_in_range_and_reflects() {
    let mut r = JRand::new(42);
    for _ in 0..1000 {
        let v = offspring_attribute(30.0, 30.0, 15.0, 30.0, &mut r);
        assert!((27.75..30.0).contains(&v), "parents at the maximum: {v}");
        let v = offspring_attribute(15.0, 15.0, 15.0, 30.0, &mut r);
        assert!(v > 15.0 && v <= 17.25, "parents at the minimum: {v}");
    }
}

/// A camel is saved as tamed, wild as it is; a horse is not.
#[test]
fn a_camel_is_saved_as_tamed() {
    for (kind, tame) in [(Kind::Camel, 1), (Kind::CamelHusk, 1), (Kind::Horse, 0)] {
        let m = super::super::mob::Mob::new(kind, 1, 0, [0.0; 3], 0.0, JRand::new(1));
        assert_eq!(m.save().get("Tame"), Some(&Nbt::Byte(tame)), "{kind:?}");
    }
}

#[test]
fn every_kind_has_its_info() {
    for k in Kind::ALL.into_iter().filter(|k| handles(*k)) {
        assert_eq!(Kind::from_name(k.info().name), Some(k));
        assert!(k.is_animal());
    }
    assert_eq!(Kind::ZombieHorse.info().category, super::super::species::Category::Monster);
    assert!(Kind::SkeletonHorse.undead() && Kind::CamelHusk.undead() && !Kind::Camel.undead());
}

#[test]
fn dash_start_arms_the_cooldown() {
    // The dash launched by the player arms the cooldown: the end of the dash (cooldown < 50) waits 5 ticks.
    let mut m = super::super::mob::Mob::new(Kind::Camel, 1, 0, [0.0; 3], 0.0, JRand::new(1));
    camel::set_dash(&mut m, true);
    assert!(m.mount.dash);
    assert_eq!(m.mount.dash_cooldown, 55);
    m.mount.dash_cooldown = 30;
    camel::set_dash(&mut m, false);
    assert_eq!(m.mount.dash_cooldown, 30);
}

#[test]
fn underwater_dismount_tag() {
    for k in [
        Kind::Horse,
        Kind::Donkey,
        Kind::Mule,
        Kind::Llama,
        Kind::TraderLlama,
        Kind::ZombieHorse,
        Kind::Camel,
        Kind::Ravager,
        Kind::HappyGhast,
        Kind::Strider,
    ] {
        assert!(dismounts_underwater(k), "{k:?}");
    }
    assert!(!dismounts_underwater(Kind::SkeletonHorse) && !dismounts_underwater(Kind::CamelHusk));
}

// ---------- Host and guests ----------

fn guest(p: &Probe, seat: usize) -> &PlayerCtx {
    p.s.lan.as_ref().and_then(|l| l.guests[seat].ctx.as_deref()).expect("guest in game")
}

fn guest_mut(p: &mut Probe, seat: usize) -> &mut PlayerCtx {
    p.s.lan.as_mut().and_then(|l| l.guests[seat].ctx.as_deref_mut()).expect("guest in game")
}

/// A pilot's step is replayed from the mount's position of the last tick. The guest riding behind
/// the host on a camel takes over once the host got off, five blocks further than where it mounted;
/// then the camel is teleported under its pilot. Both times the pilot's next step is taken. Before:
/// the step was replayed from where that player had mounted, overshot, was sent back, and so were
/// all the following ones.
#[test]
fn a_mount_is_steered_from_where_the_last_tick_left_it() {
    const Z: f64 = 0.5;
    const Y: f64 = -60.0;
    let (mut p, _dir) = new_world("mount-new-pilot");
    let (_packets, _keep) = add_guest_with_packets(&mut p.s, "Guest", [0.5, Y, 3.5]);
    let mut camel = p.s.new_mob(Kind::Camel, [0.5, Y, Z], 0.0);
    camel.equipment[SADDLE] = Some(crate::player::Stack { id: "minecraft:saddle".into(), count: 1, components: None });
    let id = camel.id;
    p.s.add_mob(camel);
    let mount = |s: &mut crate::server::Server| {
        let i = s.mob_index(id).expect("camel");
        let mut m = s.mobs.list.take(i).expect("camel");
        let mounted = s.player_start_riding(&mut m);
        s.mobs.list.put(i, m);
        s.teleport = None;
        mounted
    };
    assert!(p.s.as_player(None, mount), "the host mounts");
    assert!(p.s.as_player(Some(0), mount), "the guest mounts behind");
    // One step of the pilot, then the camel's tick; where the camel ends up.
    let step = |p: &mut Probe, pilot: Option<usize>, x: f64| {
        p.s.as_player(pilot, |s| s.move_vehicle([x, Y, Z], 0.0, 0.0, true));
        p.s.tick_passengers(id);
        p.s.mob_ref(id).expect("camel").pos()[0]
    };
    p.s.tick_passengers(id);
    for k in 1..=10 {
        let x = 0.5 + 0.5 * f64::from(k);
        assert_eq!(step(&mut p, None, x), x, "the host steers");
    }
    p.s.player_stop_riding();
    p.s.tick_passengers(id);
    assert_eq!(step(&mut p, Some(0), 5.6), 5.6, "the guest takes over where the host left the camel");
    let i = p.s.mob_index(id).expect("camel");
    p.s.mobs.list.get_mut(i).expect("camel").set_pos([12.5, Y, Z]);
    p.s.tick_passengers(id);
    assert_eq!(step(&mut p, Some(0), 12.6), 12.6, "a teleported camel goes on from its new place");
    p.s.lan_close();
}

/// A lightning bolt strikes every player of its world who stands in its box, not only the one the
/// world ticks with; a guest at the same coordinates in another world is left alone, and so is the
/// host out of its reach. Before: the guests were never struck.
#[test]
fn a_lightning_bolt_strikes_the_guests_of_its_world() {
    let (mut p, _dir) = new_world("lightning-guests");
    let at = [10.5, -60.0, 10.5];
    let (_elsewhere, _keep) = add_guest_with_packets(&mut p.s, "Elsewhere", at);
    let (_struck, _keep_too) = add_guest_with_packets(&mut p.s, "Struck", at);
    guest_mut(&mut p, 0).client_world = "minecraft:the_nether".into();
    let before = (p.s.life.vit.health, guest(&p, 0).vit.health, guest(&p, 1).vit.health);
    p.s.spawn_lightning(at, false);
    p.s.bolts_tick();
    assert_eq!(guest(&p, 1).vit.health, before.2 - 5.0, "the guest under the bolt");
    assert_eq!(guest(&p, 0).vit.health, before.1, "the guest of another world");
    assert_eq!(p.s.life.vit.health, before.0, "the host, out of reach");
    p.s.lan_close();
}

/// Whether advancement `id` is done for the host and for the first guest.
fn done(p: &Probe, id: &str) -> (bool, bool) {
    let i = p.s.prog.tree.get(id).unwrap_or_else(|| panic!("advancement {id}"));
    (p.s.prog.done(i), guest(p, 0).prog.done(i))
}

/// A bolt that vanishes on a lightning rod without setting fire, a villager near it: every player
/// of the world around it gets the advancement. Before: only the player the world ticks with.
#[test]
fn a_vanishing_lightning_bolt_is_credited_to_every_player_around() {
    const ID: &str = "minecraft:adventure/lightning_rod_with_villager_no_fire";
    let (mut p, _dir) = new_world("lightning-witness");
    let (_packets, _keep) = add_guest_with_packets(&mut p.s, "Guest", [0.5, -60.0, 3.5]);
    run(&mut p, "difficulty easy"); // no fire around the rod
    run(&mut p, "setblock 10 -60 10 minecraft:lightning_rod");
    let villager = p.s.new_mob(Kind::Villager, [16.5, -60.0, 10.5], 0.0);
    p.s.add_mob(villager);
    p.s.spawn_lightning([10.5, -59.0, 10.5], false);
    assert_eq!(done(&p, ID), (false, false));
    // At most three flashes, each lit again within eleven ticks.
    for _ in 0..60 {
        p.s.bolts_tick();
    }
    assert!(p.s.mobs.mounts.bolts.is_empty(), "the bolt is spent");
    assert_eq!(done(&p, ID), (true, true), "advancement (host, guest)");
    p.s.lan_close();
}

/// The strike of a bolt a guest called with a channeling trident on a villager is the guest's.
/// Before: it was credited to the player the world ticks with, the host.
#[test]
fn a_channeled_lightning_bolt_is_credited_to_its_thrower() {
    let (mut p, _dir) = new_world("lightning-thrower");
    let (_packets, _keep) = add_guest_with_packets(&mut p.s, "Guest", [0.5, -60.0, 3.5]);
    let at = [10.5, -60.0, 10.5];
    let villager = p.s.new_mob(Kind::Villager, at, 0.0);
    p.s.add_mob(villager);
    p.s.as_player(Some(0), |s| s.spawn_lightning(at, true));
    p.s.bolts_tick();
    assert_eq!(done(&p, "minecraft:adventure/very_very_frightening"), (false, true), "advancement (host, guest)");
    p.s.lan_close();
}
