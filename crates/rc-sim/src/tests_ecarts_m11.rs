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

/// A hit gets the sleeper up, even one its invulnerability window absorbs; a hit of nothing or
/// refused does not. Before: the player was hurt lying down and slept on.
#[test]
fn a_hit_wakes_the_sleeper() {
    let (mut p, _dir) = with_bed("m11-hit");
    lie(&mut p);
    assert!(!p.s.hurt("minecraft:magic", 0.0));
    let _ = run(&mut p, "effect give @p minecraft:fire_resistance 60");
    assert!(!p.s.hurt("minecraft:in_fire", 1.0));
    assert_eq!(p.s.life.vit.sleeping, Some(HEAD), "nothing, or a refused hit: asleep");
    assert!(p.s.hurt("minecraft:magic", 5.0));
    assert_woken(&p, "a hit");
    assert_eq!(p.s.life.vit.health, 15.0);
    assert_eq!(p.s.life.weather.sleep.1, 0, "sleepers counted again");
    let teleports = p.take_events().iter().filter(|e| matches!(e, Event::Teleport(_))).count();
    assert_eq!(teleports, 1, "its client is moved beside the bed");

    lie(&mut p);
    assert!(!p.s.hurt("minecraft:magic", 1.0), "setup: absorbed by the invulnerability window");
    assert_woken(&p, "an absorbed hit");
}

/// Killed in bed: out of it, and the new player starts with no sleep behind it.
#[test]
fn killed_in_bed_frees_it_and_forgets_the_sleep() {
    let (mut p, _dir) = with_bed("m11-killed");
    lie(&mut p);
    let _ = run(&mut p, "kill @p");
    assert_woken(&p, "death");
    p.s.life.vit.sleep_timer = 57;
    p.s.perform_respawn();
    assert_eq!((p.s.life.vit.sleeping, p.s.life.vit.sleep_timer), (None, 0));
}

/// The knockback leaves from where the hit player stands once up, not from its pillow: a blow from
/// a point between the two pushes it away from the bed. Before: towards the bed, lying.
#[test]
fn knockback_starts_beside_the_bed() {
    let (mut p, _dir) = with_bed("m11-knockback");
    let stand = standing_place(&mut p);
    lie(&mut p);
    let pillow = p.s.pos;
    let between = [(stand[0] + pillow[0]) / 2.0, -60.0, (stand[2] + pillow[2]) / 2.0];
    let away = |v: [f64; 3]| v[0] * (stand[0] - pillow[0]) + v[2] * (stand[2] - pillow[2]);
    p.s.mobs.player_vel = [0.0; 3];
    let _ = run(&mut p, &format!("damage @p 1 minecraft:mob_attack at {} {} {}", between[0], between[1], between[2]));
    assert_woken(&p, "/damage");
    assert_eq!(p.s.pos, stand);
    assert!(away(p.s.mobs.player_vel) > 0.1, "pushed towards the bed: {:?}", p.s.mobs.player_vel);

    // An arrow pushes along its flight, wherever the player is.
    lie(&mut p);
    p.s.life.vit.cooldown = 0;
    p.s.mobs.player_vel = [0.0; 3];
    let arrow = p.s.test_proj(crate::projectiles::PKind::Arrow);
    let _ = p.s.proj_damage(&arrow, crate::mobs::mob::Ent::Player, "minecraft:arrow", 1.0, None, (-1.0, 0.0));
    assert_woken(&p, "an arrow");
    let [x, _, z] = p.s.mobs.player_vel;
    assert!(x > 0.1 && z.abs() < 1.0e-9, "not along the flight: {:?}", p.s.mobs.player_vel);

    // The blast of a rocket is a projectile's too, but pushes away from the rocket.
    lie(&mut p);
    p.s.life.vit.cooldown = 0;
    p.s.mobs.player_vel = [0.0; 3];
    let from_pillow = (between[0] - pillow[0], between[2] - pillow[2]);
    let rocket = p.s.test_proj(crate::projectiles::PKind::Firework);
    let _ = p.s.proj_damage(&rocket, crate::mobs::mob::Ent::Player, "minecraft:fireworks", 1.0, None, from_pillow);
    assert_woken(&p, "a rocket");
    assert!(away(p.s.mobs.player_vel) > 0.1, "a rocket pushed towards the bed: {:?}", p.s.mobs.player_vel);
}

/// The place an explosion hit the player, where a fall is measured from, is noted once the hit got
/// it out of bed. Before: the pillow.
#[test]
fn an_explosion_is_noted_where_the_sleeper_gets_up() {
    let (mut p, _dir) = with_bed("m11-impact");
    let stand = standing_place(&mut p);
    lie(&mut p);
    let blast = crate::mobs::explode::Blast::Block;
    p.s.explode_with(None, None, None, [6.5, -59.0, 3.5], 3.0, false, "minecraft:explosion", blast);
    assert_woken(&p, "an explosion");
    let impact = p.s.prog.expl_impact.as_ref().map(|(at, _)| *at);
    assert_eq!(impact, Some(stand));
}

/// `/tp` and `/spreadplayers` get the sleeper up first, here and to another world; `~` is measured
/// from the pillow and applied beside the bed. Before: the player was moved asleep and its next
/// tick laid it back or left the bed occupied for good.
#[test]
fn teleport_commands_wake_the_sleeper() {
    let (mut p, _dir) = with_bed("m11-tp");
    let stand = standing_place(&mut p);
    lie(&mut p);
    let _ = run(&mut p, "tp @p 6.5 -60 6.5");
    assert_woken(&p, "tp");
    assert_eq!(p.s.pos, [6.5, -60.0, 6.5]);
    assert_eq!(p.s.life.weather.sleep.1, 0, "sleepers counted again");

    lie(&mut p);
    let _ = run(&mut p, "execute as @p at @s run tp @s ~1 ~ ~");
    assert_woken(&p, "relative tp");
    assert_eq!(p.s.pos, [stand[0] + 1.0, stand[1], stand[2]]);

    lie(&mut p);
    let _ = run(&mut p, "spreadplayers 6 6 1 2 false @p");
    assert_woken(&p, "spreadplayers");
    assert!(p.s.pos[0] >= 4.0 && p.s.pos[2] >= 4.0, "spread: {:?}", p.s.pos);

    lie(&mut p);
    let _ = run(&mut p, "execute in minecraft:the_nether run tp @p 0.5 80 0.5");
    assert_eq!((p.s.dim.name.as_str(), p.s.life.vit.sleeping), (NETHER, None));
    let bed_free = p.s.in_world(OVERWORLD, |w| w.prop(HEAD, PropKey::Occupied) == Some("false"));
    assert!(bed_free, "bed still occupied in the world left");
}

/// A sleeper turned spectator gets up at its next tick; until it is up, its head lies straight.
#[test]
fn a_spectator_does_not_sleep_and_a_sleeper_looks_straight() {
    let (mut p, _dir) = with_bed("m11-spectator");
    lie(&mut p);
    p.s.pitch = 40.0;
    p.s.lost_bed_tick();
    assert_eq!((p.s.life.vit.sleeping, p.s.pitch), (Some(HEAD), 0.0));
    p.s.set_game_mode(3);
    p.s.lost_bed_tick();
    assert_woken(&p, "spectator");
}

/// Neither the steps nor the look a client sends from its bed count; one that claims to be more
/// than a block away is put back, with the look it asked for. Before: a client could walk away
/// asleep.
#[test]
fn a_sleeper_ignores_the_moves_of_its_client() {
    let (mut p, _dir) = with_bed("m11-moves");
    lie(&mut p);
    let [x, y, z] = p.s.pos;
    let look = (p.s.yaw, p.s.pitch);
    p.s.on_move(Some([x + 0.5, y, z]), Some((90.0, 30.0)), true, false);
    p.s.on_move(None, Some((90.0, 30.0)), true, false);
    assert_eq!((p.s.pos, (p.s.yaw, p.s.pitch)), ([x, y, z], look));
    assert!(p.take_events().is_empty(), "nothing to answer");

    p.s.on_move(Some([x + 2.0, y, z]), Some((90.0, 30.0)), true, false);
    assert_eq!((p.s.pos, p.s.yaw, p.s.pitch), ([x, y, z], 90.0, 30.0));
    assert!(p.s.teleport.is_some(), "put back in its bed");
    assert_eq!(p.s.life.vit.sleeping, Some(HEAD));
}

/// Leaving the world gets the host up before its file is written: the bed is free and the player
/// beside it at the next opening. Before: the bed stayed occupied for good.
#[test]
fn closing_the_world_frees_the_hosts_bed() {
    let (mut p, dir) = with_bed("m11-close");
    let stand = standing_place(&mut p);
    lie(&mut p);
    p.s.close();
    assert_woken(&p, "closing");
    drop(p);
    let mut p = Probe::open(&dir, Arc::new(rc_testdata::version_data().expect("26.3 version data missing")));
    assert_eq!((p.s.life.vit.sleeping, p.s.pos), (None, stand));
    p.s.load_now(&[(0, 0)]);
    assert!(!occupied(&p));
}

/// A night save followed by a cut: the player file holds the bed and the sleep counter. The bed is
/// freed as the player enters the game again; the player stays where the file puts it, on the bed,
/// and hears nothing of it. Before: neither was written, the bed stayed occupied for good.
#[test]
fn a_player_saved_asleep_comes_back_up_and_its_bed_free() {
    let (mut p, dir) = with_bed("m11-saved");
    lie(&mut p);
    p.s.life.vit.sleep_timer = 57;
    let pillow = p.s.pos;
    p.s.save(true);
    drop(p);
    let mut p = Probe::open(&dir, Arc::new(rc_testdata::version_data().expect("26.3 version data missing")));
    assert_eq!((p.s.life.vit.sleeping, p.s.life.vit.sleep_timer, p.s.pos), (Some(HEAD), 57, pillow), "as saved");
    p.s.join();
    assert_woken(&p, "entering the game");
    assert_eq!(p.s.pos, pillow);
    let animated = p.take_events().iter().any(|e| matches!(e, Event::Entity(EntityEvent::Animate { .. })));
    assert!(!animated, "no waking shown to a client that never saw it asleep");
}

/// The sleep counter outlives a save also when up (its last ten ticks), like the game's.
#[test]
fn the_sleep_counter_is_saved() {
    let (mut p, dir) = new_world("m11-counter");
    p.s.life.vit.sleep_timer = 104;
    p.s.save(true);
    drop(p);
    let p = Probe::open(&dir, Arc::new(rc_testdata::version_data().expect("26.3 version data missing")));
    assert_eq!(p.s.life.vit.sleep_timer, 104);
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

/// Sizes of the player in single precision, multiplied by the scale before being widened: standing
/// 0.6000000238418579 wide and 1.7999999523162842 high. Before: 0.6 and 1.8 exactly.
#[test]
fn player_boxes_use_single_precision_sizes() {
    let (mut p, _dir) = new_world("m11-sizes");
    let wide = |s: f32| (f64::from(0.6f32 * s), f64::from(1.8f32 * s), f64::from(1.62f32 * s));
    assert_eq!(p.s.player_dims(), wide(1.0));
    assert_eq!(PlayerPose::Swimming.scaled_dims(1.0), (f64::from(0.6f32), f64::from(0.6f32), f64::from(0.4f32)));
    let _ = run(&mut p, "attribute @p minecraft:scale base set 0.7");
    assert_eq!(p.s.player_dims(), wide(0.7));
    let b = p.s.player_aabb();
    assert_eq!(b.max[1] - p.s.pos[1], (p.s.pos[1] + f64::from(1.8f32 * 0.7)) - p.s.pos[1]);
}

/// A player half as tall again touches a portal and comes out of the other with its own box: 0.45
/// from the frame, not 0.3. Before: every player crossed as one of the ordinary size.
#[test]
fn a_scaled_player_crosses_a_portal_with_its_own_box() {
    let (mut p, _dir) = new_world("m11-portal");
    let _ = run(&mut p, "fill 4 -60 0 7 -56 0 minecraft:obsidian");
    let _ = run(&mut p, "fill 5 -59 0 6 -57 0 minecraft:nether_portal[axis=x]");
    p.s.pos = [5.1, -59.0, -0.4];
    p.s.player_portal_tick();
    assert!(p.s.dims.player.proc.is_none(), "an ordinary player does not reach it");
    let _ = run(&mut p, "attribute @p minecraft:scale base set 1.5");
    p.s.player_portal_tick();
    assert!(p.s.dims.player.proc.is_some(), "a larger one does");

    p.s.game_mode = 1; // no delay
    p.s.pos = [5.1, -59.0, 0.5];
    for _ in 0..3 {
        p.s.player_portal_tick();
    }
    assert_eq!(p.s.dim.name, NETHER, "setup: crossed");
    let from_frame = p.s.pos[0] - p.s.pos[0].floor();
    assert!((from_frame - 0.45).abs() < 1.0e-6, "{from_frame} from the frame");
}

/// Gets the player off a vehicle just summoned at (8.5, 0.5): where it is set down.
fn get_off(p: &mut Probe, vehicle: &str) -> [f64; 3] {
    p.s.pos = [8.5, -60.0, 0.5];
    let _ = run(p, &format!("summon minecraft:{vehicle} 8.5 -60 0.5 {{Tags:[\"ridden\"],NoAI:1b}}"));
    let _ = run(p, "ride @p mount @e[tag=ridden,limit=1]");
    assert!(p.s.player_leave_any_vehicle(), "setup: riding the {vehicle}");
    let at = p.s.pos;
    let _ = run(p, "kill @e[tag=ridden]");
    p.s.teleport = None;
    at
}

/// A player gets off a vehicle in its own size: half as tall, it fits under a ceiling that turns
/// the others away; twice as large, it is set down further from a boat or a horse. Before: every
/// player got off as one of the ordinary size.
#[test]
fn a_scaled_player_gets_off_with_its_own_box() {
    let (mut p, _dir) = new_world("m11-dismount");
    let open = get_off(&mut p, "minecart");
    let near = ["oak_boat", "horse"].map(|v| (v, get_off(&mut p, v)));
    let _ = run(&mut p, "attribute @p minecraft:scale base set 2");
    let from = |at: [f64; 3]| (at[0] - 8.5).hypot(at[2] - 0.5);
    for (v, near) in near {
        let far = get_off(&mut p, v);
        assert!(from(far) > from(near) + 0.25, "{v}: {far:?}, ordinary size {near:?}");
    }

    let cell = open.map(|v| v.floor() as i32);
    let _ = run(&mut p, &format!("setblock {} {} {} minecraft:stone", cell[0], cell[1] + 1, cell[2]));
    let _ = run(&mut p, "attribute @p minecraft:scale base set 1");
    assert_ne!(get_off(&mut p, "minecart"), open, "setup: too low for the ordinary size");
    let _ = run(&mut p, "attribute @p minecraft:scale base set 0.5");
    assert_eq!(get_off(&mut p, "minecart"), open, "half the size, under the block");
}

/// The chorus fruit looks for room for the player's own box: three times as tall, it never lands
/// under a ceiling four blocks high, where the ordinary player does. Before: it landed there.
#[test]
fn the_chorus_fruit_takes_the_players_own_box() {
    let (mut p, _dir) = new_world("m11-chorus");
    let _ = run(&mut p, "fill -10 -56 -10 11 -56 11 minecraft:stone");
    let landings = |p: &mut Probe| {
        (0..32)
            .filter(|_| {
                p.s.pos = [0.5, -60.0, 0.5];
                p.s.teleport = None;
                p.s.chorus_teleport(16.0, true) && p.s.pos[1] < -56.0
            })
            .count()
    };
    assert!(landings(&mut p) > 0, "setup: the ordinary player lands under the ceiling");
    let _ = run(&mut p, "attribute @p minecraft:scale base set 3");
    assert_eq!(landings(&mut p), 0, "5.4 blocks tall under a ceiling at 4");
}
