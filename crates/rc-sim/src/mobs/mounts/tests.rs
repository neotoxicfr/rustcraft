//! Tests of mounts (F04): attribute draws, inheritance, info sheets, NBT.

use super::super::jrand::JRand;
use super::super::species::Kind;
use super::super::tests_spawn_paths::add_guest_with_packets;
use super::*;
use crate::blocks::probe::Probe;
use crate::other_dimension_send_tests::new_world;

#[test]
fn ranges_match_the_game() {
    let (hl, hh) = health_range();
    assert_eq!((hl, hh), (15.0, 30.0));
    let (jl, jh) = jump_range();
    assert!((jl - 0.4).abs() < 1e-6 && (jh - 1.0).abs() < 1e-6);
    let (sl, sh) = speed_range();
    assert!((sl - 0.1125).abs() < 1e-6 && (sh - 0.3375).abs() < 1e-6);
}

#[test]
fn offspring_stays_in_range_and_reflects() {
    let mut r = JRand::new(42);
    for _ in 0..1000 {
        let v = offspring_attribute(30.0, 30.0, 15.0, 30.0, &mut r);
        assert!((15.0..=30.0 + 1e-9).contains(&v) || v < 30.0 + 4.5, "{v}");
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
