//! Hardcore death, what wakes a sleeper and how it is saved, equip sounds of the swap key, player
//! boxes in single precision. Fresh flat worlds (26.3 version data mandatory).

use std::path::PathBuf;
use std::sync::Arc;

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_proto_v777::play::SoundRef;

use crate::blocks::probe::Probe;
use crate::dims::{NETHER, OVERWORLD};
use crate::mobs::PlayerPose;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

/// Foot and head of the bed of `with_bed`.
const FOOT: [i32; 3] = [2, -60, 0];
const HEAD: [i32; 3] = [3, -60, 0];

/// A flat world at night, a bed two blocks from the player.
fn with_bed(tag: &str) -> (Probe, PathBuf) {
    let (mut p, dir) = new_world(tag);
    p.run(concat!(
        "setblock 2 -60 0 minecraft:red_bed[facing=east,part=foot]\n",
        "setblock 3 -60 0 minecraft:red_bed[facing=east,part=head]\n",
    ));
    for c in &mut p.s.clocks {
        c.1 = 18000;
    }
    (p, dir)
}

/// The player lies down from beside the bed, its client having answered everything.
fn lie(p: &mut Probe) {
    p.s.pos = [1.5, -60.0, 1.5];
    p.s.yaw = 0.0;
    assert!(p.s.use_bed(FOOT));
    assert_eq!(p.s.life.vit.sleeping, Some(HEAD), "setup: in bed");
    p.s.teleport = None;
    let _ = p.take_events();
}

fn occupied(p: &Probe) -> bool {
    p.s.prop(HEAD, PropKey::Occupied) == Some("true")
}

/// Up by a forced waking, the bed free.
#[track_caller]
fn assert_woken(p: &Probe, by: &str) {
    assert_eq!(p.s.life.vit.sleeping, None, "{by}: still in bed");
    assert_eq!(p.s.life.vit.sleep_timer, 0, "{by}: forced waking");
    assert!(!occupied(p), "{by}: bed still occupied");
    assert_eq!(p.s.player_pose(), PlayerPose::Standing, "{by}: pose");
}

/// Where the player of `lie` stands once up.
fn standing_place(p: &mut Probe) -> [f64; 3] {
    lie(p);
    p.s.stop_sleep_in_bed(true, true);
    p.s.pos
}

fn equip_sounds(p: &Probe) -> usize {
    let reg = p.s.data.registry("minecraft:sound_event").expect("sound registry");
    let generic = "minecraft:item.armor.equip_generic";
    let is = |e: &Event| match e {
        Event::Sound(s) => match &s.sound {
            SoundRef::Id(i) => reg.entries.get(*i as usize).is_some_and(|n| n == generic),
            SoundRef::Named(n) => n == generic,
        },
        _ => false,
    };
    p.take_events().iter().filter(|e| is(e)).count()
}

fn shield() -> Option<Stack> {
    Some(Stack { id: "minecraft:shield".into(), count: 1, components: None })
}

/// A player who died in a hardcore world comes back as a spectator, told after the respawn; the
/// end credits are no death. Before: it came back in survival and kept playing.
#[test]
fn a_hardcore_death_makes_a_spectator() {
    let (mut p, _dir) = new_world("m11-hardcore");
    p.s.level.hardcore = true;
    let _ = run(&mut p, "kill @p");
    assert!(p.s.life.vit.dead, "setup: dead");
    let _ = p.take_events();
    p.s.perform_respawn();
    assert_eq!(p.s.game_mode, 3, "spectator after the respawn");
    let events = p.take_events();
    let respawn = events.iter().position(|e| matches!(e, Event::Respawn { .. })).expect("the respawn");
    let told = events.iter().position(|e| matches!(e, Event::GameEvent { kind: 3, param } if *param == 3.0));
    assert!(told.is_some_and(|at| at > respawn), "the mode is told after the respawn: {told:?} / {respawn}");

    p.s.set_game_mode(0);
    p.s.respawn_after_credits();
    assert_eq!(p.s.game_mode, 0, "the credits leave the mode alone");
    p.s.level.hardcore = false;
    let _ = run(&mut p, "kill @p");
    p.s.perform_respawn();
    assert_eq!(p.s.game_mode, 0, "an ordinary world keeps the mode");
}

/// The swap key equips each hand with what it receives: a shield sounds as it reaches the off
/// hand, not as it comes back. Over a slot of the inventory, the off hand is filled silently.
/// Before: no sound in the first case, one in the last.
#[test]
fn the_swap_key_sounds_a_shield_reaching_the_off_hand() {
    let (mut p, _dir) = new_world("m11-shield");
    p.s.slots[36] = shield();
    p.s.held = 0;
    let _ = p.take_events();
    p.s.on_hand_action(6);
    assert_eq!((&p.s.slots[36], &p.s.slots[45]), (&None, &shield()));
    assert_eq!(equip_sounds(&p), 1, "shield in the off hand");
    p.s.on_hand_action(6);
    assert_eq!((&p.s.slots[36], &p.s.slots[45]), (&shield(), &None));
    assert_eq!(equip_sounds(&p), 0, "shield back in the main hand");

    p.s.slots.swap(36, 9);
    p.s.on_click(0, 0, 9, 40, crate::menus::mode::SWAP, Vec::new(), None);
    assert_eq!((&p.s.slots[9], &p.s.slots[45]), (&None, &shield()), "swapped from the inventory");
    assert_eq!(equip_sounds(&p), 0, "swapped over a slot");
}
