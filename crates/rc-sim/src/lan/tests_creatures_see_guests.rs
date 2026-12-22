//! Mobs deal with every player of the world on the local network: they pick a guest as their
//! target (the nearest, or the highest for a phantom), freeze under a guest's gaze, retaliate
//! against the guest who hit them, and hurt the guest they fight or touch.

use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, host_ready, join, open, publish, server_tick};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::mobs::wild::fox::{add_trusted, alertable};

/// A world open to one guest, at night: the host at `host`, the guest at `guest_at`, both ready.
fn host_and_guest(tag: &str, host: [f64; 3], guest_at: [f64; 3]) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, host);
    guest_ready(&mut t, guest_at);
    match t.s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
        Some(c) => c.1 = 18000,
        None => t.s.clocks.push(("minecraft:overworld".into(), 18000)),
    }
    (t, g)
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

fn mob_mut(t: &mut T, id: i32) -> &mut Mob {
    let i = t.s.mob_index(id).expect("mob");
    t.s.mobs.list.get_mut(i).expect("mob")
}

/// A few ticks for the mobs just spawned: a hit at a mob's very first tick carries the stamp its
/// retaliation objective starts from, and is not taken as a new one (as in the game).
fn let_mobs_live(t: &mut T) {
    for _ in 0..5 {
        server_tick(t);
    }
}

/// The guest hits mob `id` with its fist.
fn guest_hits(t: &mut T, id: i32) {
    t.s.as_guest(0, |sv| {
        sv.mobs.attack_ticker = 100;
        sv.player_attack(id);
    });
}

/// Yaw and pitch that turn eyes at `eye` toward `to`.
fn gaze(eye: [f64; 3], to: [f64; 3]) -> (f32, f32) {
    let (dx, dy, dz) = (to[0] - eye[0], to[1] - eye[1], to[2] - eye[2]);
    ((dz.atan2(dx).to_degrees() - 90.0) as f32, (-(dy.atan2((dx * dx + dz * dz).sqrt())).to_degrees()) as f32)
}

/// The guest looks at mob `id`'s eyes.
fn guest_looks_at(t: &mut T, id: i32) {
    let to = [mob(t, id).pos()[0], mob(t, id).eye_y(), mob(t, id).pos()[2]];
    let p = guest(t).pos;
    let (yaw, pitch) = gaze([p[0], p[1] + 1.62, p[2]], to);
    let c = guest_mut(t);
    (c.yaw, c.pitch) = (yaw, pitch);
}

/// Ticks the server until `done` holds (at most `limit` ticks); returns the ticks it took.
fn ticks_until(t: &mut T, limit: u32, mut each: impl FnMut(&mut T), mut done: impl FnMut(&T) -> bool) -> Option<u32> {
    for tick in 1..=limit {
        each(t);
        server_tick(t);
        if done(t) {
            return Some(tick);
        }
    }
    None
}

/// A zombie next to the guest, the host far across the floor: it takes the guest (the nearest
/// player) as its target and hurts it; the host is left alone. Fails on the code before (a mob's
/// target could only be the host: the zombie walked to the host and hit it); sabotage verified
/// (failure): the search trying the installed player alone.
#[test]
fn a_zombie_fights_the_nearest_guest() {
    let (mut t, _g) = host_and_guest("zombie-guest", feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    let z = spawn(&mut t, Kind::Zombie, feet([5, FLOOR + 1, 2]));
    let guest_id = guest(&t).player_id;
    let hurt = ticks_until(&mut t, 300, |_| {}, |t| guest(t).vit.health < 20.0);
    assert!(hurt.is_some(), "the zombie never hurt the guest (target {:?})", mob(&t, z).target);
    assert_eq!(mob(&t, z).bound_player(), Some(guest_id), "the zombie deals with the guest");
    assert_eq!(t.s.life.vit.health, 20.0, "the host far away was left alone");
}

/// The guest swims four blocks from a dolphin, the host stands farther away: the dolphin swims with
/// the guest, who alone gets its grace, without being bound to them; it stops with their swim. The
/// nearest player decides, as in the game: the host come nearer without swimming, the dolphin joins
/// nobody. A dolphin after the host still swims with the guest, one after the guest does not.
/// Fails on the code before (only the host was looked at: the guest got nothing).
#[test]
fn a_dolphin_swims_with_the_guest() {
    use crate::mobs::sealife::goals::AGoal;
    let (mut t, _g) = host_and_guest("dolphin-guest", feet([-8, FLOOR + 1, 0]), feet([4, FLOOR + 1, 0]));
    let mut m = t.s.new_mob(Kind::Dolphin, feet([0, FLOOR + 1, 0]), 0.0);
    let guest_id = guest(&t).player_id;
    guest_mut(&mut t).swimming = true;

    let mut g = AGoal::SwimWithPlayer { player: None };
    assert!(t.s.dolphin_can_use(&mut g, &mut m), "the guest swims next to it");
    assert!(matches!(g, AGoal::SwimWithPlayer { player: Some(id) } if id == guest_id), "{g:?}");
    t.s.dolphin_start(&mut g, &mut m);
    let grace = |fx: &crate::effects::Effects| fx.get("minecraft:dolphins_grace").map(|e| e.dur);
    assert_eq!((grace(&guest(&t).fx), grace(t.s.fx())), (Some(100), None), "the guest alone gets its grace");
    t.s.dolphin_tick(&mut g, &mut m);
    assert_eq!(m.look.wanted[0], guest(&t).pos[0], "it looks at the guest");
    assert_eq!(m.bound_player(), None, "its own target stays its own business");
    assert!(t.s.dolphin_can_continue(&mut g, &mut m));
    guest_mut(&mut t).swimming = false;
    assert!(!t.s.dolphin_can_continue(&mut g, &mut m), "the guest stopped swimming");

    let joins = |t: &mut T, m: &mut Mob| {
        let mut joined = false;
        t.s.with_mob_player(m, |s, m| joined = s.dolphin_can_use(&mut AGoal::SwimWithPlayer { player: None }, m));
        joined
    };
    guest_mut(&mut t).swimming = true;
    m.target = Some(Ent::Player);
    assert!(joins(&mut t, &mut m), "after the host, it swims with the guest");
    m.bind_to_player(guest_id);
    assert!(!joins(&mut t, &mut m), "after the guest");
    m.target = None;
    assert!(joins(&mut t, &mut m));
    host_ready(&mut t, feet([-2, FLOOR + 1, 0]));
    assert!(!joins(&mut t, &mut m), "the host, nearer, does not swim");
}

/// A phantom above both players picks the highest one, the guest on a pillar, the host on the
/// floor. Fails on the code before (the phantom only knew the host); sabotage verified
/// (failure): the candidates left in seat order instead of by height.
#[test]
fn a_phantom_picks_the_highest_player_a_guest() {
    let (mut t, _g) = host_and_guest("phantom-guest", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 6, 0]));
    let ph = spawn(&mut t, Kind::Phantom, feet([0, FLOOR + 20, 0]));
    let guest_id = guest(&t).player_id;
    let found = ticks_until(&mut t, 200, |_| {}, |t| t.s.mob_ref(ph).is_some_and(|m| m.target.is_some()));
    assert!(found.is_some(), "the phantom never picked a target");
    assert_eq!(mob(&t, ph).target, Some(Ent::Player));
    assert_eq!(mob(&t, ph).bound_player(), Some(guest_id), "the phantom picked the guest, the higher player");
}

/// The guest stands over a happy ghast nobody rides, the host on the floor: the ghast stays still
/// under them, but not under a spectator nor under the guest once they ride a ghast. Fails on the
/// code before (only the host's place counted: the ghast could leave).
#[test]
fn a_happy_ghast_stays_still_under_a_guest() {
    let (mut t, _g) = host_and_guest("ghast-guest", feet([-8, FLOOR + 1, -8]), feet([8, FLOOR + 1, 8]));
    let ghast = spawn(&mut t, Kind::HappyGhast, feet([0, FLOOR + 3, 0]));
    let still = |t: &mut T, over: bool| {
        let top = mob(t, ghast).bbox().max[1];
        let [x, _, z] = mob(t, ghast).pos();
        guest_mut(t).pos = if over { [x, top + 0.5, z] } else { feet([8, FLOOR + 1, 8]) };
        mob_mut(t, ghast).rec.still_timeout = 0;
        server_tick(t);
        mob(t, ghast).rec.still_timeout > 0
    };
    assert!(!still(&mut t, false), "nobody on top");
    assert!(still(&mut t, true), "the guest is on top");
    guest_mut(&mut t).game_mode = 3;
    assert!(!still(&mut t, true), "a spectator does not hold it");
    guest_mut(&mut t).game_mode = 0;
    let other = spawn(&mut t, Kind::HappyGhast, feet([0, FLOOR + 20, 0]));
    guest_mut(&mut t).ride.vehicle = Some(other);
    assert!(!still(&mut t, true), "a ghast's rider does not hold it");
}

/// The guest's eyes stay inside a creaking, the host far away: it counts them as stuck after more
/// than four tests in a row, and starts over once they are out. Fails on the code before (only the
/// host's eyes were tested: never stuck).
#[test]
fn a_creaking_notices_a_guest_stuck_inside_it() {
    use crate::mobs::recent::creaking::player_stuck_in_you;
    let (mut t, _g) = host_and_guest("creaking-stuck", feet([-8, FLOOR + 1, -8]), feet([0, FLOOR + 1, 5]));
    let c = spawn(&mut t, Kind::Creaking, feet([0, FLOOR + 1, -1]));
    let guest_id = guest(&t).player_id;
    let sensed = |t: &T| mob(t, c).bm.brain.as_ref().is_some_and(|b| b.nearby_players.contains(&guest_id));
    assert!(ticks_until(&mut t, 60, |_| {}, sensed).is_some(), "the guest was never sensed");
    let mut m = mob(&t, c).clone();
    m.rec.stuck_counter = 0;
    guest_mut(&mut t).pos = m.pos();
    let tests: Vec<bool> = (0..6).map(|_| player_stuck_in_you(&t.s, &mut m)).collect();
    assert_eq!(tests, [false, false, false, false, true, true]);
    guest_mut(&mut t).pos[0] += 3.0;
    assert!(!player_stuck_in_you(&t.s, &mut m));
    assert_eq!(m.rec.stuck_counter, 0, "out of it: the count starts over");
}

/// A creaking 6 blocks from the guest, the host behind it looking away: the guest's gaze
/// activates it against the guest and freezes it. Fails on the code before (only the host's gaze
/// counted: the creaking walked on); sabotage verified (failure): the nearby players' list left
/// empty.
#[test]
fn a_guest_gaze_activates_and_freezes_a_creaking() {
    let (mut t, _g) = host_and_guest("creaking-guest", feet([-5, FLOOR + 1, -5]), feet([0, FLOOR + 1, 5]));
    t.s.yaw = 180.0;
    let c = spawn(&mut t, Kind::Creaking, feet([0, FLOOR + 1, -1]));
    let guest_id = guest(&t).player_id;
    let frozen = ticks_until(
        &mut t,
        100,
        |t| guest_looks_at(t, c),
        |t| t.s.mob_ref(c).is_some_and(|m| m.rec.active && !m.rec.can_move),
    );
    assert!(frozen.is_some(), "the creaking never froze under the guest's gaze");
    assert_eq!(mob(&t, c).bound_player(), Some(guest_id), "activated against the guest");
}

/// The guest hits a zombie that has had its first ticks (a hit at its very first tick carries
/// the stamp its retaliation objective starts from, and is ignored): the zombie leaves the
/// nearer host and retaliates against the guest. Fails on the code before (the hit recorded "the
/// player", read back as the host when the zombie ticked); sabotage verified (failure): the
/// binding on a hurt removed.
#[test]
fn a_zombie_hit_by_a_guest_retaliates_against_the_guest() {
    let (mut t, g) = host_and_guest("zombie-hit", feet([-3, FLOOR + 1, 0]), feet([4, FLOOR + 1, 0]));
    let z = spawn(&mut t, Kind::Zombie, feet([0, FLOOR + 1, 0]));
    let _ = g;
    let_mobs_live(&mut t);
    guest_hits(&mut t, z);
    let guest_id = guest(&t).player_id;
    assert_eq!(mob(&t, z).bound_player(), Some(guest_id), "the hit names the guest");
    let hurt = ticks_until(&mut t, 200, |_| {}, |t| guest(t).vit.health < 20.0);
    assert!(hurt.is_some(), "the zombie never hit back at the guest");
    assert_eq!(t.s.life.vit.health, 20.0, "the host was spared");
}

/// A zombified piglin angry at the guest, its target lost, the host nearer: its search for a
/// player it is angry at takes the guest. Fails on the code before (its anger counted for every
/// player the search tried: it took the nearer host); sabotage verified (failure): the bound
/// player test taken out of the anger test.
#[test]
fn an_angry_mob_seeks_the_guest_it_is_angry_at_not_the_nearer_host() {
    let (mut t, _g) = host_and_guest("anger-names-guest", feet([0, FLOOR + 1, -3]), feet([0, FLOOR + 1, 8]));
    let p = spawn(&mut t, Kind::ZombifiedPiglin, feet([0, FLOOR + 1, 0]));
    let (guest_id, guest_uuid, now) = (guest(&t).player_id, guest(&t).uuid, t.s.time);
    let m = mob_mut(&mut t, p);
    m.bind_to_player(guest_id);
    m.anger_target = Some(Ent::Player);
    m.anger_end = now + 600;
    m.pig.anger_uuid = Some(guest_uuid);
    let found = ticks_until(&mut t, 200, |_| {}, |t| mob(t, p).target.is_some());
    assert!(found.is_some(), "the angry piglin never took a target");
    assert_eq!(mob(&t, p).target, Some(Ent::Player));
    assert_eq!(mob(&t, p).bound_player(), Some(guest_id), "the piglin went for the guest it is angry at");
}

/// The guest hits a zombified piglin; a second one, nearer the host, answers its call for help:
/// it fights the guest too, and the host is left alone. Fails on the code before (the piglin
/// called got "the player" without the caller's: it ticked with the host and went for them);
/// sabotage verified (failure): the caller's player not passed on.
#[test]
fn a_mob_called_for_help_against_the_guest_fights_the_guest() {
    let (mut t, _g) = host_and_guest("help-against-guest", feet([-6, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let hit = spawn(&mut t, Kind::ZombifiedPiglin, feet([1, FLOOR + 1, 0]));
    let called = spawn(&mut t, Kind::ZombifiedPiglin, feet([-3, FLOOR + 1, 0]));
    let guest_id = guest(&t).player_id;
    let_mobs_live(&mut t);
    guest_hits(&mut t, hit);
    let answered = ticks_until(&mut t, 40, |_| {}, |t| mob(t, called).target.is_some());
    assert!(answered.is_some(), "the second piglin never answered the call for help");
    assert_eq!(mob(&t, called).bound_player(), Some(guest_id), "the piglin called fights the guest");
    let _ = ticks_until(&mut t, 200, |_| {}, |_| false);
    assert_eq!(t.s.life.vit.health, 20.0, "the host was left alone");
}

/// The guest angers a zombified piglin, is away (dead) two seconds and back before the anger
/// ends: the piglin goes for the guest again, like the game's anger, which names the player
/// wherever they are. Fails on the code before (the absence made it forget the guest and its
/// anger: calm on their return); sabotage verified (failure): the absence forgetting the anger.
#[test]
fn anger_at_a_guest_lasts_through_their_absence() {
    let (mut t, _g) = host_and_guest("anger-absence", feet([-14, FLOOR + 1, 0]), feet([2, FLOOR + 1, 0]));
    let p = spawn(&mut t, Kind::ZombifiedPiglin, feet([0, FLOOR + 1, 0]));
    let guest_id = guest(&t).player_id;
    let_mobs_live(&mut t);
    guest_hits(&mut t, p);
    let angry = ticks_until(&mut t, 40, |_| {}, |t| mob(t, p).target == Some(Ent::Player));
    assert!(angry.is_some(), "the piglin hit never fought back");
    guest_mut(&mut t).vit.dead = true;
    let _ = ticks_until(&mut t, 40, |_| {}, |_| false);
    let m = mob(&t, p);
    assert_eq!(m.target, None, "the piglin stopped chasing the absent guest");
    assert_eq!((m.bound_player(), m.anger_target), (Some(guest_id), Some(Ent::Player)), "its anger at them lasts");
    let c = guest_mut(&mut t);
    (c.vit.dead, c.vit.health) = (false, 20.0);
    let back = ticks_until(&mut t, 200, |_| {}, |t| mob(t, p).target == Some(Ent::Player));
    assert!(back.is_some(), "the piglin let the guest back alone");
    assert_eq!(mob(&t, p).bound_player(), Some(guest_id), "it went for the guest again");
    assert_eq!(t.s.life.vit.health, 20.0, "the host far away was left alone");
}

/// Mob `id` read back from a save in which it is angry at the player or mob `uuid` for 30 s.
fn read_back_angry_at(t: &mut T, id: i32, uuid: u128) {
    let end = t.s.time + 600;
    let m = mob_mut(t, id);
    let mut e = m.save();
    crate::nbtio::set(&mut e, "angry_at", crate::nbtio::uuid_nbt(uuid));
    crate::nbtio::set(&mut e, "anger_end_time", rc_proto::nbt::Nbt::Long(end));
    m.load(&e);
}

/// The UUID mob `id` would be saved as angry at.
fn saved_angry_at(t: &T, id: i32) -> Option<u128> {
    crate::nbtio::uuid(mob(t, id).save().get("angry_at"))
}

/// A wolf and an iron golem read back angry at the guest, the host nearer: at their first tick
/// they take the guest up as their target, and the wolf bites the guest. Fails on the code before
/// (the saved UUID was compared with the host's alone, then looked for among the mobs: nobody
/// was taken up).
#[test]
fn reloaded_mobs_take_up_their_anger_at_the_guest() {
    let (mut t, _g) = host_and_guest("reloaded-anger", feet([0, FLOOR + 1, -3]), feet([0, FLOOR + 1, 5]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let wolf = spawn(&mut t, Kind::Wolf, feet([0, FLOOR + 1, 0]));
    let golem = spawn(&mut t, Kind::IronGolem, feet([4, FLOOR + 1, 0]));
    for id in [wolf, golem] {
        read_back_angry_at(&mut t, id, guest_uuid);
    }
    server_tick(&mut t);
    for id in [wolf, golem] {
        let m = mob(&t, id);
        assert_eq!((m.target, m.anger_target), (Some(Ent::Player), Some(Ent::Player)), "{:?}: target", m.kind);
        assert_eq!(m.bound_player(), Some(guest_id), "{:?}: the player it means", m.kind);
    }
    let hurt = ticks_until(&mut t, 200, |_| {}, |t| guest(t).vit.health < 20.0);
    assert!(hurt.is_some(), "the guest was never hurt");
    assert_eq!(t.s.life.vit.health, 20.0, "the host was left alone");
}

/// While the guest it is angry at stands in another world, a wolf read back means nobody of its
/// own world (neither the host nor the guest); the guest back, the wolf goes for them. Fails on
/// the code before (it never found the guest again).
#[test]
fn a_reloaded_wolf_waits_for_the_guest_gone_to_another_world() {
    let (mut t, _g) = host_and_guest("anger-other-world", feet([0, FLOOR + 1, -3]), feet([0, FLOOR + 1, 5]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let wolf = spawn(&mut t, Kind::Wolf, feet([0, FLOOR + 1, 0]));
    read_back_angry_at(&mut t, wolf, guest_uuid);
    let here = std::mem::replace(&mut guest_mut(&mut t).client_world, "minecraft:the_nether".into());
    let i = t.s.mob_index(wolf).expect("wolf");
    let mut m = t.s.mobs.list.take(i).expect("wolf");
    crate::mobs::persistent_anger::relink(&mut t.s, &mut m);
    assert_eq!((m.target, m.anger_target, m.bound_player()), (None, None, None), "the guest is not of its world");
    t.s.mobs.list.put(i, m);
    guest_mut(&mut t).client_world = here;
    let found = ticks_until(&mut t, 200, |_| {}, |t| mob(t, wolf).target.is_some());
    assert!(found.is_some(), "the wolf let the guest back alone");
    assert_eq!((mob(&t, wolf).target, mob(&t, wolf).bound_player()), (Some(Ent::Player), Some(guest_id)));
}

/// A wolf chasing the host who hit it is hit by the guest and turns on them: from then on its
/// anger names the guest, in its save too. Fails on the code before (both targets being "the
/// player", the save kept the host's UUID).
#[test]
fn a_wolf_turning_on_the_guest_is_saved_angry_at_the_guest() {
    let (mut t, _g) = host_and_guest("anger-changes-player", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let (host_uuid, guest_uuid, guest_id) = (t.s.uuid, guest(&t).uuid, guest(&t).player_id);
    let wolf = spawn(&mut t, Kind::Wolf, feet([0, FLOOR + 1, 0]));
    let_mobs_live(&mut t);
    t.s.mobs.attack_ticker = 100;
    t.s.player_attack(wolf);
    let angry = ticks_until(&mut t, 40, |_| {}, |t| mob(t, wolf).target == Some(Ent::Player));
    assert!(angry.is_some(), "the wolf hit by the host never fought back");
    assert_eq!(saved_angry_at(&t, wolf), Some(host_uuid), "angry at the host first");
    // Past the time a hurt mob takes no second hit.
    let _ = ticks_until(&mut t, 20, |_| {}, |_| false);
    guest_hits(&mut t, wolf);
    assert_eq!(mob(&t, wolf).bound_player(), Some(guest_id), "the hit names the guest");
    let _ = ticks_until(&mut t, 4, |_| {}, |_| false);
    let m = mob(&t, wolf);
    assert_eq!((m.target, m.bound_player()), (Some(Ent::Player), Some(guest_id)), "it turned on the guest");
    assert_eq!(saved_angry_at(&t, wolf), Some(guest_uuid), "its anger still names the host");
}

/// A wolf angry at a guest who is away (dead) keeps its anger while the host, installed instead,
/// plays in creative mode. Fails on the code before (the host's game mode ended the anger at
/// the guest).
#[test]
fn a_wolfs_anger_at_an_absent_guest_outlives_the_hosts_creative_mode() {
    let (mut t, _g) = host_and_guest("anger-host-creative", feet([-6, FLOOR + 1, 0]), feet([2, FLOOR + 1, 0]));
    let guest_uuid = guest(&t).uuid;
    t.s.game_mode = 1;
    let wolf = spawn(&mut t, Kind::Wolf, feet([0, FLOOR + 1, 0]));
    let_mobs_live(&mut t);
    guest_hits(&mut t, wolf);
    let angry = ticks_until(&mut t, 40, |_| {}, |t| mob(t, wolf).target == Some(Ent::Player));
    assert!(angry.is_some(), "the wolf hit never fought back");
    guest_mut(&mut t).vit.dead = true;
    let _ = ticks_until(&mut t, 20, |_| {}, |_| false);
    assert_eq!(mob(&t, wolf).target, None, "it stopped chasing the absent guest");
    assert_eq!(saved_angry_at(&t, wolf), Some(guest_uuid), "its anger at the guest lasts");
    assert!(mob(&t, wolf).is_angry(t.s.time), "its anger at the guest lasts its time");
}

/// A hive angers its bees with only the guest in its area, the host far away: a bee goes for
/// the guest. Fails on the code before (only the host's box was looked at: no bee angered);
/// sabotage verified (failure): the other players left out of the hive's area.
#[test]
fn a_hive_angers_its_bees_at_the_guest_near_it() {
    let (mut t, _g) = host_and_guest("hive-guest", feet([-20, FLOOR + 1, 0]), feet([2, FLOOR + 1, 0]));
    let bee = spawn(&mut t, Kind::Bee, feet([0, FLOOR + 2, 0]));
    let guest_id = guest(&t).player_id;
    crate::mobs::wild::hive::anger_nearby(&mut t.s, [0, FLOOR + 1, 0]);
    assert_eq!(mob(&t, bee).target, Some(Ent::Player), "the bee was angered");
    assert_eq!(mob(&t, bee).bound_player(), Some(guest_id), "at the guest, the only player near the hive");
}

/// A villager resents the guest and thinks nothing of the host, who stands nearer the golem: the
/// village's golem goes for the guest. While the guest is dead the golem chases nobody, and it
/// goes for the guest again on their return. Fails on the code before (only the installed
/// player, the host, was held against the villagers' opinion: the golem stayed calm).
#[test]
fn a_village_golem_goes_for_the_guest_its_villagers_resent() {
    let (mut t, _g) = host_and_guest("golem-guest", feet([-2, FLOOR + 1, 0]), feet([4, FLOOR + 1, 0]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let villager = spawn(&mut t, Kind::Villager, feet([0, FLOOR + 1, 3]));
    let gossips = &mut mob_mut(&mut t, villager).npc.as_mut().expect("villager").gossips;
    gossips.add(guest_uuid, crate::mobs::villager::G_MAJOR_NEG, 100);
    let golem = spawn(&mut t, Kind::IronGolem, feet([-1, FLOOR + 1, -3]));
    let chases = |t: &T| mob(t, golem).target == Some(Ent::Player);
    assert!(ticks_until(&mut t, 40, |_| {}, chases).is_some(), "the golem never defended the village");
    assert_eq!(mob(&t, golem).bound_player(), Some(guest_id), "it goes for the guest");
    let hurt = ticks_until(&mut t, 300, |_| {}, |t| guest(t).vit.health < 20.0);
    assert!(hurt.is_some(), "the golem never hurt the guest");
    guest_mut(&mut t).vit.dead = true;
    server_tick(&mut t);
    assert!(ticks_until(&mut t, 40, |_| {}, chases).is_none(), "the golem turned on the host");
    let c = guest_mut(&mut t);
    (c.vit.dead, c.vit.health) = (false, 20.0);
    assert!(ticks_until(&mut t, 40, |_| {}, chases).is_some(), "the golem let the guest back alone");
    assert_eq!(mob(&t, golem).bound_player(), Some(guest_id), "it goes for the guest again");
    assert_eq!(t.s.life.vit.health, 20.0, "the host was left alone");
}

/// Micro-bench (ignored, `--ignored --nocapture`): what ticking a mob with its guest installed
/// adds, one round trip of the installed player (guest in, host back), and a zombie's tick bound
/// to the host then to the guest. Figures only printed (never asserted).
#[test]
#[ignore = "micro-bench"]
fn bench_mob_ticked_with_its_guest() {
    let (mut t, _g) = host_and_guest("bench-bound", feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    const ROUNDS: u32 = 200_000;
    let start = std::time::Instant::now();
    for _ in 0..ROUNDS {
        t.s.switch_installed_player(Some(0));
        t.s.switch_installed_player(None);
    }
    let round_trip = start.elapsed().as_nanos() as f64 / f64::from(ROUNDS);
    println!("[bench] installed player round trip (guest in, host back): {round_trip:.0} ns");
    let z = spawn(&mut t, Kind::Zombie, feet([0, FLOOR + 1, 0]));
    let host_id = t.s.player_id;
    let guest_id = guest(&t).player_id;
    for (who, id) in [("host", host_id), ("guest", guest_id)] {
        const TICKS: u32 = 20_000;
        let i = t.s.mob_index(z).expect("zombie");
        let mut m = t.s.mobs.list.take(i).expect("zombie");
        let start = std::time::Instant::now();
        for _ in 0..TICKS {
            m.bind_to_player(id);
            m.set_pos_axis(0, 0.5);
            t.s.tick_mob(&mut m);
        }
        let per_tick = start.elapsed().as_nanos() as f64 / f64::from(TICKS);
        t.s.mobs.list.put(i, m);
        println!("[bench] zombie tick bound to the {who}: {per_tick:.0} ns");
    }
}

/// A slime touching the guest hurts it, the host far away untouched: the guest's own contact
/// with the cubes (already in its own tick before this mission: passes on the code before).
#[test]
fn a_slime_touching_the_guest_hurts_it() {
    let (mut t, _g) = host_and_guest("slime-guest", feet([-5, FLOOR + 1, -5]), feet([4, FLOOR + 1, 4]));
    let mut slime = t.s.new_mob(Kind::Slime, feet([4, FLOOR + 1, 4]), 0.0);
    slime.set_size(4, true);
    t.s.add_mob(slime);
    let hurt = ticks_until(&mut t, 100, |_| {}, |t| guest(t).vit.health < 20.0);
    assert!(hurt.is_some(), "the slime never hurt the guest it touches");
    assert_eq!(t.s.life.vit.health, 20.0, "the host far away was untouched");
}

// ---------- The ender dragon ----------

use crate::mobs::end::phases::Phase;

/// A dragon out of the world list at `at`, in `phase`, with its own state apart.
fn dragon_in(t: &mut T, at: [f64; 3], phase: Phase) -> (Mob, Box<crate::mobs::end::dragon::Dragon>) {
    let mut m = t.s.new_mob(Kind::EnderDragon, at, 0.0);
    let mut d = m.end.dragon.take().expect("dragon state");
    d.set_phase(phase);
    (m, d)
}

/// Phase, player strafed and player dealt with of dragon `id` in the world list.
fn dragon_aim(t: &T, id: i32) -> (Phase, Option<i32>, Option<i32>) {
    let m = mob(t, id);
    let d = m.end.dragon.as_ref().expect("dragon state");
    (d.phase, d.ph.strafe_player, m.bound_player())
}

/// A crystal of the fight just broken near the guest: its id.
fn broken_crystal(t: &mut T) -> i32 {
    let id = t.s.spawn_crystal(feet([3, FLOOR + 1, 3]), 0.0, false);
    t.s.mobs.end.crystals.iter_mut().find(|c| c.id == id).expect("crystal").removed = true;
    id
}

/// A sitting dragon scanning, the host in creative across the floor, a guest in survival in
/// sight 8 blocks away at the dragon's height: the dragon attacks the guest. Fails on the code
/// before (only the installed host was tried, rejected as creative: the dragon kept scanning).
#[test]
fn a_sitting_dragon_attacks_a_guest_in_sight() {
    let (mut t, _g) = host_and_guest("dragon-scan", feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 0]));
    t.s.game_mode = 1;
    let air = t.s.default_state("minecraft:air");
    for (x, z) in (-6..=6).flat_map(|x| (-6..=6).map(move |z| (x, z))) {
        for y in FLOOR + 7..=FLOOR + 12 {
            t.s.set_block([x, y, z], air, 2);
        }
    }
    let (mut m, mut d) = dragon_in(&mut t, feet([-3, FLOOR + 1, 0]), Phase::SittingScanning);
    d.ph.scan_time = 30;
    t.s.phase_tick(&mut m, &mut d);
    // The search leaves the player found installed for the rest of the dragon's tick.
    t.s.switch_installed_player(None);
    assert_eq!(d.phase, Phase::SittingAttacking, "the dragon did not attack the guest in sight");
    assert_eq!(m.bound_player(), Some(guest(&t).player_id), "the dragon deals with the guest");
}

/// A fight crystal broken by nobody (a command), the host in creative, a guest in survival: the
/// circling dragon strafes the guest, the nearest player it may attack, and deals with them; the
/// host is installed back. Then a crystal the guest breaks itself, the dragon dealing with nobody:
/// it strafes the guest and deals with them. Fails on the code before (the first break only tried
/// the installed host: no strafe; the second left the dragon unbound, its next ticks aiming at the
/// host's position).
#[test]
fn a_broken_crystal_sends_the_dragon_at_a_guest() {
    let (mut t, _g) = host_and_guest("dragon-crystal", feet([-5, FLOOR + 1, -5]), feet([4, FLOOR + 1, 4]));
    t.s.game_mode = 1;
    let guest_id = guest(&t).player_id;
    let mut m = t.s.new_mob(Kind::EnderDragon, feet([0, FLOOR + 40, 0]), 0.0);
    let dragon = m.id;
    m.end.dragon.as_mut().expect("dragon state").set_phase(Phase::HoldingPattern);
    let mut f = crate::mobs::end::fight::Fight::with_players_in_bar();
    f.dragon_uuid = Some(m.uuid);
    t.s.mobs.end.fight = Some(Box::new(f));
    t.s.add_mob(m);

    let c = broken_crystal(&mut t);
    t.s.fight_crystal_destroyed(c, None);
    assert_eq!(dragon_aim(&t, dragon), (Phase::StrafePlayer, Some(guest_id), Some(guest_id)));
    assert_eq!(t.s.installed_seat(), None, "the host is installed back");

    let m = mob_mut(&mut t, dragon);
    m.bound_player_id = None;
    m.end.dragon.as_mut().expect("dragon state").set_phase(Phase::HoldingPattern);
    t.s.game_mode = 0;
    let c = broken_crystal(&mut t);
    t.s.as_guest(0, |sv| sv.fight_crystal_destroyed(c, Some(Ent::Player)));
    assert_eq!(dragon_aim(&t, dragon), (Phase::StrafePlayer, Some(guest_id), Some(guest_id)));
}

/// A dragon strafing the guest is hit by the host: it goes on strafing the guest, up to the
/// fireball flying their way, while the hit stays credited to the host. Fails on the code before
/// (the dragon, now dealing with the host, left the strafe without firing).
#[test]
fn a_dragon_hit_by_the_host_goes_on_strafing_the_guest() {
    // Host and guest on opposite sides of the dragon.
    let (mut t, _g) = host_and_guest("dragon-strafe-hit", feet([0, FLOOR + 1, 14]), feet([0, FLOOR + 1, -14]));
    let (guest_id, host_id) = (guest(&t).player_id, t.s.player_id);
    let air = t.s.default_state("minecraft:air");
    // Open air between the dragon and the guest.
    for (x, z) in (-2..=2).flat_map(|x| (-16..=2).map(move |z| (x, z))) {
        for y in FLOOR + 1..=FLOOR + 14 {
            t.s.set_block([x, y, z], air, 2);
        }
    }
    let (mut m, mut d) = dragon_in(&mut t, feet([0, FLOOR + 10, 0]), Phase::StrafePlayer);
    d.ph.strafe_attack = Some(Ent::Player);
    d.ph.strafe_player = Some(guest_id);
    // Facing the guest (a dragon's nose points away from its yaw), one tick short of firing.
    m.yaw = 0.0;
    m.head_yaw = 0.0;
    d.ph.strafe_charge = 3;
    m.end.dragon = Some(d);
    m.bind_to_player(guest_id);
    assert!(t.s.dragon_hurt(&mut m, "minecraft:player_attack", 4.0, Some(Ent::Player), None, None));
    assert_eq!(m.bound_player(), Some(host_id), "the hit is the host's");

    let mut d = m.end.dragon.take().expect("dragon state");
    t.s.with_mob_player(&mut m, |s, m| {
        s.phase_tick(m, &mut d);
        assert_eq!(s.installed_seat(), None, "the host is installed back for the rest of the tick");
    });
    assert_eq!((d.phase, d.ph.strafe_charge), (Phase::StrafePlayer, 4), "the hit ended the strafe of the guest");
    assert_eq!(m.bound_player(), Some(host_id), "the credit of the hit stays the host's");
    t.s.with_mob_player(&mut m, |s, m| s.phase_tick(m, &mut d));
    assert_eq!(d.phase, Phase::HoldingPattern, "the fireball ends the strafe");
    let is_ball = |p: &&crate::projectiles::Proj| p.kind == crate::projectiles::PKind::DragonFireball;
    let ball = t.s.proj.list.iter().find(is_ball).expect("fireball fired");
    assert!(ball.vel[2] < 0.0, "the fireball does not fly at the guest: {:?}", ball.vel);
}

/// A dragon strafing a guest who died: the strafe ends instead of going on against the host
/// installed in their place.
#[test]
fn a_dragon_strafing_a_guest_gone_leaves_the_host_alone() {
    let (mut t, _g) = host_and_guest("dragon-strafe-gone", feet([-5, FLOOR + 1, -5]), feet([4, FLOOR + 1, 4]));
    let guest_id = guest(&t).player_id;
    let (mut m, mut d) = dragon_in(&mut t, feet([0, FLOOR + 20, 0]), Phase::StrafePlayer);
    d.ph.strafe_attack = Some(Ent::Player);
    d.ph.strafe_player = Some(guest_id);
    guest_mut(&mut t).vit.dead = true;
    t.s.phase_tick(&mut m, &mut d);
    assert_eq!(d.phase, Phase::HoldingPattern, "the dragon went on strafing, now against the host");
    // The host itself, strafed, stays the target.
    d.set_phase(Phase::StrafePlayer);
    d.ph.strafe_attack = Some(Ent::Player);
    d.ph.strafe_player = Some(t.s.player_id);
    t.s.phase_tick(&mut m, &mut d);
    assert_eq!(d.phase, Phase::StrafePlayer, "the strafe of the host ended");
}

/// One contact pass of a flying dragon that deals with the host, only its part `part` (at `at`)
/// near the players, its body at the origin. Both players are at rest and out of the delay
/// between two wing hits. Checks that the host is installed back for the rest of the tick and that the
/// dragon still deals with them.
fn dragon_part_touches(t: &mut T, part: usize, at: [f64; 3]) {
    let host_id = t.s.player_id;
    (t.s.mobs.player_ticks, t.s.mobs.player_vel) = (100, [0.0; 3]);
    let c = guest_mut(t);
    (c.player_ticks, c.player_vel) = (100, [0.0; 3]);
    let (mut m, mut d) = dragon_in(t, feet([0, FLOOR + 40, 0]), Phase::HoldingPattern);
    d.parts = [feet([0, FLOOR + 40, 0]); 8];
    d.parts[part] = at;
    m.bind_to_player(host_id);
    t.s.with_mob_player(&mut m, |s, m| {
        s.dragon_contacts(m, &mut d);
        assert_eq!(s.installed_seat(), None, "the host is installed back for the rest of the tick");
    });
    assert_eq!(m.bound_player(), Some(host_id), "the dragon went on dealing with the host");
}

/// Health of the host, then of the guest.
fn healths(t: &T) -> (f32, f32) {
    (t.s.life.vit.health, guest(t).vit.health)
}

const DRAGON_HEAD: usize = crate::mobs::end::dragon::HEAD;
const DRAGON_WING: usize = crate::mobs::end::dragon::WING1;

/// A dragon dealing with the host (who hit it last) charges through the guest: its head bites the
/// guest, not the host out of reach. Fails on the code before (only the installed player, the
/// host, was looked at: the guest lost nothing).
#[test]
fn a_dragon_dealing_with_the_host_bites_the_guest_in_its_way() {
    let (mut t, _g) = host_and_guest("dragon-bite-guest", feet([-9, FLOOR + 1, 0]), feet([4, FLOOR + 1, 0]));
    dragon_part_touches(&mut t, DRAGON_HEAD, feet([4, FLOOR + 1, 0]));
    let (host, guest) = healths(&t);
    assert_eq!(host, 20.0, "the host out of reach was bitten");
    assert!(guest < 20.0, "the head went through the guest");
}

/// Both players in the mouth of the dragon: both are bitten, as hard. Fails on the code before
/// (the host alone was).
#[test]
fn a_dragon_bites_every_player_in_its_mouth() {
    let (mut t, _g) = host_and_guest("dragon-bite-both", feet([0, FLOOR + 1, 0]), feet([1, FLOOR + 1, 0]));
    dragon_part_touches(&mut t, DRAGON_HEAD, feet([0, FLOOR + 1, 0]));
    let (host, guest) = healths(&t);
    assert!(host < 20.0, "the host was not bitten");
    assert_eq!(guest, host, "the guest was not bitten like the host");
}

/// A wing over the guest alone, then over both players, one on each side of the body: every one
/// touched is pushed away from the body, each from where they stand, and hurt. Fails on the code
/// before (the guest was neither pushed nor hurt).
#[test]
fn a_dragon_wing_pushes_and_hurts_every_player_it_touches() {
    let (mut t, _g) = host_and_guest("dragon-wing-guest", feet([-9, FLOOR + 1, 0]), feet([4, FLOOR + 1, 0]));
    dragon_part_touches(&mut t, DRAGON_WING, feet([4, FLOOR + 1, 0]));
    assert_eq!((t.s.life.vit.health, t.s.mobs.player_vel), (20.0, [0.0; 3]), "the wing reached the host");
    assert!(guest(&t).vit.health < 20.0, "the wing did not hurt the guest");
    assert!(guest(&t).player_vel[0] > 0.0, "the wing did not push the guest: {:?}", guest(&t).player_vel);

    let (mut t, _g) = host_and_guest("dragon-wing-both", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    dragon_part_touches(&mut t, DRAGON_WING, feet([0, FLOOR + 1, 0]));
    let (host, guest_health) = healths(&t);
    assert!(host < 20.0, "the wing did not hurt the host");
    assert_eq!(guest_health, host, "the wing did not hurt the guest like the host");
    let (host_vel, guest_vel) = (t.s.mobs.player_vel, guest(&t).player_vel);
    assert!(host_vel[0] < 0.0, "the host was not pushed away from the body: {host_vel:?}");
    assert!(guest_vel[0] > 0.0, "the guest was not pushed away from the body: {guest_vel:?}");
}

/// A guest in creative or spectating is neither pushed nor hurt by the dragon, whose contact with
/// the host beside them goes on as usual. Sabotage verified (failure): the creative mode not asked.
#[test]
fn a_dragon_spares_a_guest_in_creative_or_spectating() {
    for (mode, tag) in [(1, "dragon-creative"), (3, "dragon-spectator")] {
        let (mut t, _g) = host_and_guest(tag, feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
        guest_mut(&mut t).game_mode = mode;
        for (part, x) in [(DRAGON_WING, 0), (DRAGON_HEAD, 3)] {
            dragon_part_touches(&mut t, part, feet([x, FLOOR + 1, 0]));
            let untouched = (guest(&t).vit.health, guest(&t).player_vel);
            assert_eq!(untouched, (20.0, [0.0; 3]), "game mode {mode}, part {part}");
        }
        assert!(t.s.life.vit.health < 20.0, "game mode {mode}: the wing did not hurt the host");
    }
}

/// A witch four blocks from the guest, the host farther but within its range: its player search
/// takes the nearest player, the guest. Fails on the code before (the witch only tried the host,
/// whom it then chased).
#[test]
fn a_witch_takes_the_nearest_player_a_guest() {
    let (mut t, _g) = host_and_guest("witch-guest", feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    let w = spawn(&mut t, Kind::Witch, feet([5, FLOOR + 1, 1]));
    let guest_id = guest(&t).player_id;
    let found = ticks_until(&mut t, 400, |_| {}, |t| t.s.mob_ref(w).is_some_and(|m| m.target.is_some()));
    assert!(found.is_some(), "the witch never took a target");
    assert_eq!(mob(&t, w).target, Some(Ent::Player));
    assert_eq!(mob(&t, w).bound_player(), Some(guest_id), "the witch picked the guest, the nearer player");
}

/// An evoker (without AI, so it keeps its target) fighting the guest; its vex next to the host
/// copies the evoker's target: the guest, the vex bound like its owner. Fails on the code before
/// (the vex took "the player" unbound: the host it ticked with).
#[test]
fn a_vex_copies_its_evokers_guest_target() {
    let (mut t, _g) = host_and_guest("vex-guest", feet([-2, FLOOR + 1, 0]), feet([5, FLOOR + 1, 5]));
    let e = spawn(&mut t, Kind::Evoker, feet([4, FLOOR + 1, 4]));
    let guest_id = guest(&t).player_id;
    let evoker_uuid = mob(&t, e).uuid;
    let ev = mob_mut(&mut t, e);
    ev.no_ai = true;
    ev.bind_to_player(guest_id);
    ev.target = Some(Ent::Player);
    let v = spawn(&mut t, Kind::Vex, feet([-1, FLOOR + 2, 0]));
    let vex = mob_mut(&mut t, v);
    vex.ill.owner = Some(evoker_uuid);
    vex.ill.owner_id = Some(e);
    let found = ticks_until(&mut t, 100, |_| {}, |t| t.s.mob_ref(v).is_some_and(|m| m.target.is_some()));
    assert!(found.is_some(), "the vex never took a target");
    assert_eq!(mob(&t, v).target, Some(Ent::Player));
    assert_eq!(mob(&t, v).bound_player(), Some(guest_id), "the vex fights its evoker's guest");
}

/// A fox neither naps nor sits down near a guest it has no reason to trust, the host far away,
/// under the same conditions as near the host; it does not deal with that guest for all that.
/// Fails on the code before (only the installed player, the host, was looked at).
#[test]
fn a_guest_alarms_a_fox_like_the_host() {
    let (mut t, _g) = host_and_guest("fox-alarm", feet([40, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let mut fox = t.s.new_mob(Kind::Fox, feet([0, FLOOR + 1, 0]), 0.0);
    assert!(alertable(&mut t.s, &mut fox), "guest three blocks away");
    assert_eq!((t.s.installed_seat(), fox.bound_player()), (None, None), "host back, fox bound to nobody");

    guest_mut(&mut t).sneaking = true;
    assert!(!alertable(&mut t.s, &mut fox), "crouching guest");
    guest_mut(&mut t).sneaking = false;
    guest_mut(&mut t).game_mode = 1;
    assert!(!alertable(&mut t.s, &mut fox), "guest in creative");
    guest_mut(&mut t).game_mode = 0;
    guest_mut(&mut t).pos = feet([20, FLOOR + 1, 0]);
    assert!(!alertable(&mut t.s, &mut fox), "guest out of range");
    guest_mut(&mut t).pos = feet([3, FLOOR + 1, 0]);
    add_trusted(&mut fox, guest(&t).uuid);
    assert!(!alertable(&mut t.s, &mut fox), "trusted guest");
    host_ready(&mut t, feet([-3, FLOOR + 1, 0]));
    assert!(alertable(&mut t.s, &mut fox), "host nearby, whom it does not trust");
}

/// The installed player feeds fox `m` for breeding.
fn feed(sv: &mut crate::server::Server, m: &mut Mob) {
    let slot = 36 + sv.held as usize;
    sv.slots[slot] = Some(crate::player::Stack { id: "minecraft:sweet_berries".into(), count: 1, components: None });
    assert!(sv.animal_food_interact(m, slot, "minecraft:sweet_berries"), "fox fed");
}

/// The two trusted profiles of the baby of two foxes, the first parent fed by the guest or the
/// host, the second by the guest; `before_birth` runs between the meals and the birth.
fn trusted_by_the_baby(t: &mut T, guest_feeds_first: bool, before_birth: impl FnOnce(&mut T)) -> [Option<u128>; 2] {
    let mut first = t.s.new_mob(Kind::Fox, feet([0, FLOOR + 1, 0]), 0.0);
    let mut second = t.s.new_mob(Kind::Fox, feet([1, FLOOR + 1, 0]), 0.0);
    if guest_feeds_first {
        t.s.as_guest(0, |sv| feed(sv, &mut first));
    } else {
        feed(&mut t.s, &mut first);
    }
    t.s.as_guest(0, |sv| feed(sv, &mut second));
    let partner = second.id;
    t.s.add_mob(second);
    before_birth(t);
    t.s.breed(&mut first, partner);
    let baby = t.s.mobs.list.iter().find(|m| m.kind == Kind::Fox && m.age < 0).expect("baby fox");
    let (id, trusted) = (baby.id, baby.wild.trusted);
    mob_mut(t, id).removed = true;
    mob_mut(t, id).age = 0;
    trusted
}

/// A baby fox trusts the players who fed its parents: the guest alone when it fed both, the host
/// then the guest when each fed one, nobody who has left the game since. Fails on the code before
/// (it trusted the installed player, the host, whoever had fed them).
#[test]
fn a_baby_fox_trusts_who_fed_its_parents() {
    let (mut t, _g) = host_and_guest("fox-birth", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let (host, guest) = (t.s.uuid, guest(&t).uuid);
    assert_eq!(trusted_by_the_baby(&mut t, true, |_| {}), [Some(guest), None], "the guest fed both");
    assert_eq!(trusted_by_the_baby(&mut t, false, |_| {}), [Some(host), Some(guest)], "one parent each");
    assert_eq!(trusted_by_the_baby(&mut t, false, |t| t.s.lan_leave(0)), [Some(host), None], "the guest left");
}

/// A wolf tamed by the guest counts the guest's team as its own while the host is installed: it
/// is allied to a zombie of the guest's team, not to one of no team, and stays so once its owner
/// stands in another world (the game looks for an owner in the wolf's world, then in every other
/// one). Fails on the code before (only the installed player was recognised as the owner: the
/// wolf was allied to nobody, so its targeting took the zombie); sabotage verified (failure):
/// the owner searched among the players of the wolf's world only.
#[test]
fn a_wolf_of_a_guest_is_allied_to_the_guests_team() {
    use crate::mobs::allies::Party;
    let (mut t, _g) = host_and_guest("wolf-guest-team", feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    let (guest_uuid, guest_name) = (guest(&t).uuid, guest(&t).name.clone());
    let wolf = spawn(&mut t, Kind::Wolf, feet([0, FLOOR + 1, 0]));
    let mate = spawn(&mut t, Kind::Zombie, feet([1, FLOOR + 1, 0]));
    let stranger = spawn(&mut t, Kind::Zombie, feet([2, FLOOR + 1, 0]));
    let m = mob_mut(&mut t, wolf);
    (m.tame, m.owner) = (true, Some(guest_uuid));
    let src = t.s.server_source();
    assert!(t.s.perform(src, "team add red").0);
    let mate_uuid = mob(&t, mate).uuid;
    t.s.cmd.scores.join_team(&guest_name, "red");
    t.s.cmd.scores.join_team(&crate::nbtio::uuid_text(mate_uuid), "red");
    assert_eq!(t.s.installed_seat(), None, "the host is installed");
    let allied = |t: &T, other: i32| t.s.allied(Party::Mob(mob(t, wolf)), Party::Mob(mob(t, other)));
    assert!(allied(&t, mate), "the wolf of a guest is not allied to the guest's team");
    assert!(!allied(&t, stranger), "allied to a mob of no team");
    guest_mut(&mut t).client_world = "minecraft:the_nether".to_owned();
    assert!(allied(&t, mate), "the owner is forgotten once in another world");
    assert!(!allied(&t, stranger), "allied to a mob of no team, its owner in another world");
}

/// A trader llama on the lead of a wandering trader, both standing among the players.
fn leashed_trader_llama(t: &mut T, trader_at: [f64; 3], llama_at: [f64; 3]) -> (i32, i32) {
    use crate::mobs::leash::{Anchor, Holder};
    let trader = spawn(t, Kind::WanderingTrader, trader_at);
    let llama = spawn(t, Kind::TraderLlama, llama_at);
    let uuid = mob(t, trader).uuid;
    // A trader with no despawn delay left takes its llama away with it at its first tick.
    mob_mut(t, trader).npc.as_mut().expect("trader state").despawn_delay = 6000;
    let i = t.s.mob_index(llama).expect("llama");
    let mut m = t.s.mobs.list.take(i).expect("llama");
    t.s.leash_set(&mut m, Holder::Mob(trader), Anchor::Uuid(uuid), false);
    t.s.mobs.list.put(i, m);
    (trader, llama)
}

/// The llama's defense objective asked, with the llama out of its slot as the mob tick holds it.
fn defense_can_use(t: &mut T, llama: i32) -> (bool, Option<i32>) {
    let i = t.s.mob_index(llama).expect("llama");
    let mut m = t.s.mobs.list.take(i).expect("llama");
    let mut g = crate::mobs::goals::mount_goals::MGoal::DefendTrader {
        base: crate::mobs::goals::TBase::new(false, false),
        stamp: 0,
        by: None,
    };
    let used = t.s.mount_can_use(&mut g, &mut m);
    let bound = m.bound_player();
    t.s.mobs.list.put(i, m);
    (used, bound)
}

/// The guest hits the wandering trader holding a trader llama, the host as near as the guest: the
/// llama defends the trader against the guest who hit them, bound to them, not against the host.
/// Fails on the code before (the llama judged "the player" with the host installed: it took the
/// host and stayed unbound); sabotage verified (failure): the trader's bound player left out.
#[test]
fn a_trader_llama_defends_its_trader_against_the_guest_who_hit_them() {
    let (mut t, _g) = host_and_guest("llama-defends", feet([-2, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let (trader, llama) = leashed_trader_llama(&mut t, feet([0, FLOOR + 1, 0]), feet([1, FLOOR + 1, 1]));
    let_mobs_live(&mut t);
    guest_hits(&mut t, trader);
    let guest_id = guest(&t).player_id;
    assert_eq!(mob(&t, trader).bound_player(), Some(guest_id), "the hit names the guest");
    let (used, bound) = defense_can_use(&mut t, llama);
    assert!(used, "the llama did not defend its trader");
    assert_eq!(bound, Some(guest_id), "the llama is bound to the guest who hit the trader");
    assert_eq!(t.s.installed_seat(), Some(0), "it goes on with the guest installed");
    t.s.switch_installed_player(None);
}

/// The guest who hit the trader is gone from the world (dead): the llama has nobody to defend
/// against, and does not fall back on the host standing by. Fails on the code before (it took
/// the host); sabotage verified (failure): the bound player's presence not asked.
#[test]
fn a_trader_llama_ignores_an_attacker_who_left_the_world() {
    let (mut t, _g) = host_and_guest("llama-absent", feet([-2, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let (trader, llama) = leashed_trader_llama(&mut t, feet([0, FLOOR + 1, 0]), feet([1, FLOOR + 1, 1]));
    let_mobs_live(&mut t);
    guest_hits(&mut t, trader);
    guest_mut(&mut t).vit.dead = true;
    let (used, bound) = defense_can_use(&mut t, llama);
    assert!(!used, "the llama went for someone, the attacker being away");
    assert_eq!(bound, None, "and stays unbound");
    assert_eq!(t.s.installed_seat(), None, "the host stays installed");
}

/// The skeleton trap: a living player of the world within 10 blocks of the horse springs it,
/// whoever they are; a spectator, a dead player, one in another world and one too far do not.
/// Fails on the code before (only the installed player, the host, was measured: the guest 3
/// blocks away sprang nothing); sabotage verified (failure): the guests left out.
#[test]
fn the_skeleton_trap_springs_for_a_guest_near_the_horse() {
    let (mut t, _g) = host_and_guest("trap-guest", feet([-30, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let at = feet([0, FLOOR + 1, 0]);
    assert!(t.s.player_near_alive(at, 10.0), "the guest 3 blocks away did not spring the trap");
    guest_mut(&mut t).game_mode = 3;
    assert!(!t.s.player_near_alive(at, 10.0), "a spectator sprang the trap");
    guest_mut(&mut t).game_mode = 0;
    guest_mut(&mut t).vit.dead = true;
    assert!(!t.s.player_near_alive(at, 10.0), "a dead player sprang the trap");
    guest_mut(&mut t).vit.dead = false;
    guest_mut(&mut t).pos = feet([11, FLOOR + 1, 0]);
    assert!(!t.s.player_near_alive(at, 10.0), "a player 11 blocks away sprang the trap");
    guest_mut(&mut t).pos = feet([3, FLOOR + 1, 0]);
    guest_mut(&mut t).client_world = "minecraft:the_nether".into();
    assert!(!t.s.player_near_alive(at, 10.0), "a player of another world sprang the trap");
    // The host alone, close: still springs it.
    t.s.pos = feet([2, FLOOR + 1, 0]);
    assert!(t.s.player_near_alive(at, 10.0), "the host 2 blocks away did not spring the trap");
}
