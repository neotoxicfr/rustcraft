//! What forgets a fall, what a fall does to whoever takes it, gliding, the movement the server
//! knows of a player on a mount, and the blocks a player's whole box touches. Fresh flat world; the
//! 26.3 data cache and the client jar are required (absent: FAILURE).

use rc_client::Event;
use rc_packets::play::SoundRef;

use crate::blocks::probe::{Probe, state_string};
use crate::minecart::{CKind, Cart};
use crate::mobs::mob::{Mob, Passenger};
use crate::mobs::mounts::SADDLE;
use crate::mobs::species::Kind;
use crate::mobs::tests_spawn_paths::add_guest_with_packets;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

/// First layer of air of the flat world, and the same as a height.
const Y: i32 = -60;
const G: f64 = -60.0;

fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    p.s.on_ground = true;
    p.s.life.vit.health = 20.0;
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: not a peaceful world");
    p
}

/// Puts a block without telling its neighbours nor asking whether it can stay there.
fn set(p: &mut Probe, at: [i32; 3], block: &str) {
    run(p, &format!("setblock {} {} {} {block} strict", at[0], at[1], at[2]));
}

fn block(p: &Probe, at: [i32; 3]) -> String {
    state_string(&p.s, p.s.st(at))
}

fn block_named(p: &Probe, name: &str) -> String {
    state_string(&p.s, p.s.default_state(name))
}

fn stack(id: &str) -> Option<Stack> {
    Some(Stack { id: id.into(), count: 1, components: None })
}

/// The player put at `at` in full health, off the ground unless said otherwise by the caller
/// afterwards, nothing left of what it did before.
fn place(p: &mut Probe, at: [f64; 3]) {
    let s = &mut p.s;
    s.pos = at;
    s.last_good = at;
    s.on_ground = false;
    s.life.vit.health = 20.0;
    s.life.vit.cooldown = 0;
    s.life.vit.last_damage = None;
    s.life.vit.fall = 0.0;
    s.life.vit.in_water = false;
    s.proj_player.known_move = [0.0; 3];
    s.inside_forget_player();
}

/// What is left of a fall of `fall` blocks after the tick of the player falling at `at`.
fn fall_after_tick(p: &mut Probe, at: [f64; 3], fall: f64) -> f64 {
    place(p, at);
    p.s.life.vit.fall = fall;
    p.s.vitals_tick();
    p.s.life.vit.fall
}

/// The same once the next movement packet of its client has come, still at `at`: the fluids act on the fall
/// when a movement is counted.
fn fall_after_packet(p: &mut Probe, at: [f64; 3], fall: f64) -> f64 {
    fall_after_tick(p, at, fall);
    p.s.after_move(at, false);
    p.s.life.vit.fall
}

/// Health a player loses landing at `at`, `fall` blocks already fallen, with a last descent.
fn lost_landing(p: &mut Probe, at: [f64; 3], fall: f64, descent: f64) -> f32 {
    place(p, at);
    let s = &mut p.s;
    s.life.vit.fall = fall;
    s.on_ground = true;
    s.after_move([at[0], at[1] + descent, at[2]], false);
    20.0 - s.life.vit.health
}

fn last_damage(p: &Probe) -> Option<&str> {
    p.s.life.vit.last_damage.as_ref().map(|d| d.0.as_str())
}

/// Names of the sounds among the events the host's client got, in order.
fn heard(p: &Probe) -> Vec<String> {
    let sounds = p.s.data.registry("minecraft:sound_event").expect("sound registry");
    p.take_events()
        .iter()
        .filter_map(|e| match e {
            Event::Sound(s) => Some(s),
            _ => None,
        })
        .map(|s| match &s.sound {
            SoundRef::Id(i) => sounds.entries[*i as usize].clone(),
            SoundRef::Named(n, _) => format!("{n:?}"),
        })
        .collect()
}

fn mob(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> Mob {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.no_ai = true;
    m
}

/// Runs `f` on a mob taken out of the list, as during its tick.
fn with_mob<T>(p: &mut Probe, id: i32, f: impl FnOnce(&mut crate::server::Server, &mut Mob) -> T) -> T {
    let i = p.s.mob_index(id).expect("mob");
    let mut m = p.s.mobs.list.take(i).expect("mob");
    let r = f(&mut p.s, &mut m);
    p.s.mobs.list.put(i, m);
    r
}

// ---------- What forgets a fall ----------

/// Every climbable block forgets the fall at the player's tick, the vines of the Nether and of the
/// caves too, and an open trapdoor over a ladder of the same orientation (not over another one).
#[test]
fn climbing_forgets_the_fall() {
    let mut p = world("m01-climb");
    let at = [5.5, G + 0.1, 5.5];
    for b in [
        "minecraft:ladder",
        "minecraft:scaffolding",
        "minecraft:weeping_vines",
        "minecraft:weeping_vines_plant",
        "minecraft:twisting_vines",
        "minecraft:twisting_vines_plant",
        "minecraft:cave_vines",
        "minecraft:cave_vines_plant",
    ] {
        set(&mut p, [5, Y, 5], b);
        assert_eq!(fall_after_tick(&mut p, at, 10.0), 0.0, "{b}");
    }
    set(&mut p, [5, Y, 5], "minecraft:ladder[facing=north]");
    let above = [5.5, G + 1.3, 5.5];
    for (trapdoor, left) in
        [("facing=north,open=true", 0.0), ("facing=east,open=true", 10.0), ("facing=north,open=false", 10.0)]
    {
        set(&mut p, [5, Y + 1, 5], &format!("minecraft:oak_trapdoor[half=top,{trapdoor}]"));
        assert_eq!(fall_after_tick(&mut p, above, 10.0), left, "trapdoor {trapdoor}");
    }
    // Landing at the foot of the vines: only what was fallen since the tick counts.
    set(&mut p, [5, Y, 5], "minecraft:cave_vines");
    assert_eq!(fall_after_tick(&mut p, at, 30.0), 0.0);
    let left = p.s.life.vit.fall;
    assert_eq!(lost_landing(&mut p, [5.5, G, 5.5], left, 0.1), 0.0, "hurt at the foot of the vines");
}

/// Water forgets the fall whatever holds it, and as soon as it touches the box: kelp, sea grass, a
/// bubble column, a waterlogged block, the edge of a pool beside the feet.
#[test]
fn any_water_forgets_the_fall() {
    let mut p = world("m01-water");
    let at = [5.5, G + 0.1, 5.5];
    for b in [
        "minecraft:kelp",
        "minecraft:kelp_plant",
        "minecraft:seagrass",
        "minecraft:tall_seagrass",
        "minecraft:bubble_column[drag=true]",
        "minecraft:oak_sign[waterlogged=true]",
        "minecraft:water",
    ] {
        set(&mut p, [5, Y, 5], b);
        assert_eq!(fall_after_packet(&mut p, at, 10.0), 0.0, "tick in {b}");
        assert_eq!(lost_landing(&mut p, [5.5, G, 5.5], 20.0, 0.5), 0.0, "landing in {b}");
        assert_eq!(p.s.life.vit.fall, 0.0, "landing in {b}");
    }
    // Feet in the next cell, the box over the edge of the water.
    let edge = [4.8, G, 5.5];
    assert_eq!(block(&p, [4, Y, 5]), "minecraft:air", "setup: dry feet");
    assert_eq!(fall_after_packet(&mut p, edge, 10.0), 0.0, "edge of the water");
    assert_eq!(lost_landing(&mut p, edge, 20.0, 0.5), 0.0, "landing at the edge of the water");
    assert_eq!(fall_after_packet(&mut p, [4.6, G + 0.1, 5.5], 10.0), 10.0, "beside the water");
}

/// A movement that goes up ends the fall, after the landing it may also be.
#[test]
fn going_up_ends_the_fall() {
    let mut p = world("m01-up");
    place(&mut p, [5.5, G + 5.3, 5.5]);
    p.s.life.vit.fall = 10.0;
    p.s.after_move([5.5, G + 5.0, 5.5], false);
    assert_eq!(p.s.life.vit.fall, 0.0, "pushed up during the fall");
    assert_eq!(lost_landing(&mut p, [5.5, G, 5.5], 10.0, -0.2), 7.0, "landed on a higher step");
}

/// Reaching the ground without moving (a status alone) is still a landing.
#[test]
fn ground_reached_without_moving_lands() {
    let mut p = world("m01-still");
    assert_eq!(lost_landing(&mut p, [5.5, G, 5.5], 10.0, 0.0), 7.0);
    assert_eq!(p.s.life.vit.fall, 0.0);
}

/// Caught by a boat, a minecart, a mount or a cushion: the fall is over, and getting off does not
/// bring it back.
#[test]
fn riding_forgets_the_fall() {
    let mut p = world("m01-ride");
    let pig = mob(&mut p, Kind::Pig, [5.5, G, 5.5]);
    let pig_id = pig.id;
    p.s.add_mob(pig);
    let at = [5.5, G + 3.0, 5.5];
    p.s.mobs.mounts.riding.vehicle = Some(pig_id);
    assert_eq!(fall_after_tick(&mut p, at, 10.0), 0.0, "on a mob");
    p.s.mobs.mounts.riding.vehicle = None;
    p.s.pcart.vehicle = Some(i32::MAX);
    assert_eq!(fall_after_tick(&mut p, at, 10.0), 0.0, "in a boat or a minecart");
    p.s.pcart.vehicle = None;
    p.s.deco.seat = Some(i32::MAX);
    assert_eq!(fall_after_tick(&mut p, at, 10.0), 0.0, "on a cushion");
    p.s.deco.seat = None;
    assert_eq!(fall_after_tick(&mut p, at, 10.0), 10.0, "on foot");
}

/// Powder snow: a mob with its feet in it is slowed (0.9, 1.5, 0.9) and forgets its fall, like the
/// player.
#[test]
fn powder_snow_slows_and_forgets_the_fall() {
    let mut p = world("m01-snow");
    set(&mut p, [5, Y, 5], "minecraft:powder_snow");
    set(&mut p, [5, Y + 1, 5], "minecraft:powder_snow");
    let mut z = mob(&mut p, Kind::Zombie, [5.5, G + 0.4, 5.5]);
    z.fall_distance = 10.0;
    p.s.tick_mob(&mut z);
    assert_eq!(z.stuck, [f64::from(0.9f32), 1.5, f64::from(0.9f32)], "mob not slowed");
    assert_eq!(z.fall_distance, 0.0, "mob's fall kept");
    assert_eq!(fall_after_tick(&mut p, [5.5, G + 0.4, 5.5], 10.0), 0.0, "player's fall kept");
}

/// Lava beside the feet slows the fall: any lava touching the box counts, not only at the feet.
#[test]
fn lava_touching_the_box_halves_the_fall() {
    let mut p = world("m01-lava");
    set(&mut p, [5, Y, 5], "minecraft:lava");
    assert_eq!(fall_after_packet(&mut p, [4.8, G + 0.1, 5.5], 10.0), 5.0);
}

/// Cobweb, berry bush and powder snow end a wind charge jump whose grace has elapsed.
#[test]
fn sticky_blocks_end_a_wind_charge_jump() {
    let mut p = world("m01-impulse");
    for b in ["minecraft:cobweb", "minecraft:sweet_berry_bush", "minecraft:powder_snow"] {
        set(&mut p, [5, Y, 5], b);
        for (grace, kept) in [(0, false), (20, true)] {
            place(&mut p, [5.5, G + 0.1, 5.5]);
            p.s.life.vit.impulse_impact = Some([5.5, G + 9.0, 5.5]);
            p.s.life.vit.impulse_grace = grace;
            p.s.vitals_tick();
            assert_eq!(p.s.life.vit.impulse_impact.is_some(), kept, "{b}, grace {grace}");
        }
    }
}

// ---------- What a fall does ----------

/// Slime under a sneaking player: neither bounce nor damage.
#[test]
fn sneaking_on_slime_takes_no_damage() {
    let mut p = world("m01-slime");
    set(&mut p, [5, Y - 1, 5], "minecraft:slime_block");
    for sneaking in [false, true] {
        p.s.sneaking = sneaking;
        assert_eq!(lost_landing(&mut p, [5.5, G, 5.5], 20.0, 0.5), 0.0, "sneaking {sneaking}");
    }
}

/// Fall damage sounds: the player's own client plays them, the server only tells the others.
#[test]
fn fall_damage_sounds_go_to_the_others_only() {
    let mut p = world("m01-sounds");
    let _ = p.take_events();
    assert_eq!(lost_landing(&mut p, [5.5, G, 5.5], 10.0, 0.5), 7.0);
    let own = heard(&p);
    assert!(own.iter().all(|s| !s.contains("fall")), "the host's own fall came back to it: {own:?}");
    let (to_guest, _link) = add_guest_with_packets(&mut p.s, "Guest", [5.5, G, 5.5]);
    let _ = (p.take_events(), to_guest.try_iter().count());
    let sound = p.s.peer.ids().sound;
    p.s.as_player(Some(0), |s| {
        s.life.vit.fall = 10.0;
        s.on_ground = true;
        s.after_move([5.5, G + 0.5, 5.5], false);
        assert_eq!(s.life.vit.health, 13.0, "setup: the guest is hurt");
    });
    let others = heard(&p);
    let falls: Vec<&String> = others.iter().filter(|s| s.contains("fall")).collect();
    assert_eq!(falls, ["minecraft:entity.player.big_fall", "minecraft:block.grass.fall"], "{others:?}");
    let back = to_guest.try_iter().filter(|b| packet_id(b) == sound).filter(|b| names_fall(&p, b)).count();
    assert_eq!(back, 0, "the guest's own fall came back to it");
}

fn packet_id(b: &[u8]) -> i32 {
    rc_proto::varint::read_varint(&mut rc_proto::Reader::new(b)).unwrap_or(-1)
}

/// A sound packet that names a fall sound.
fn names_fall(p: &Probe, b: &[u8]) -> bool {
    let mut r = rc_proto::Reader::new(b);
    let _ = rc_proto::varint::read_varint(&mut r);
    let id = rc_proto::varint::read_varint(&mut r).expect("sound") - 1;
    let sounds = p.s.data.registry("minecraft:sound_event").expect("sound registry");
    usize::try_from(id).is_ok_and(|i| sounds.entries[i].contains("fall"))
}

/// A mount passes its fall on with the block's factor and its damage type; what it carries takes it
/// under its own rules: any species of mount (a pig too, not only the equids), players and mobs.
#[test]
fn a_fall_reaches_every_rider() {
    let mut p = world("m01-riders");
    let zombie = mob(&mut p, Kind::Zombie, [5.5, G + 1.0, 5.5]);
    let zombie_id = zombie.id;
    p.s.add_mob(zombie);
    let me = p.s.player_id;
    place(&mut p, [5.5, G + 1.0, 5.5]);
    let mut pig = mob(&mut p, Kind::Pig, [5.5, G, 5.5]);
    pig.mount.passengers = [Passenger::Player(me), Passenger::Mob(zombie_id)].into_iter().collect();
    let grass = p.s.st([5, Y - 1, 5]);
    p.s.fall_on(&mut pig, grass, 10.0);
    assert_eq!(p.s.life.vit.health, 13.0, "player on a pig");
    let zombie = p.s.mob_ref(zombie_id).expect("zombie");
    assert_eq!(zombie.max_health() - zombie.health, 7.0, "zombie on a pig");
    // On a stalagmite, the rider of a horse is skewered too: (10 + 2.5 − 3) × 2 = 19.
    set(&mut p, [9, Y, 9], "minecraft:pointed_dripstone[vertical_direction=up,thickness=tip]");
    let tip = p.s.st([9, Y, 9]);
    place(&mut p, [9.5, G + 1.0, 9.5]);
    let mut horse = mob(&mut p, Kind::Horse, [9.5, G + 1.0, 9.5]);
    horse.mount.passengers = [Passenger::Player(me)].into_iter().collect();
    p.s.fall_on(&mut horse, tip, 10.0);
    assert_eq!((p.s.life.vit.health, last_damage(&p)), (1.0, Some("minecraft:stalagmite")));
}

// ---------- Gliding ----------

fn gliding(p: &mut Probe, at: [f64; 3], movement: [f64; 3]) {
    place(p, at);
    p.s.slots[6] = stack("minecraft:elytra");
    p.s.proj_player.fall_flying = false;
    p.s.start_fall_flying();
    assert!(p.s.proj_player.fall_flying, "setup: flight started");
    p.s.proj_player.known_move = movement;
}

/// Gliding without falling fast brings the fall back to one block at every tick, even the one that
/// ends the flight; a dive keeps it.
#[test]
fn a_slow_glide_bounds_the_fall() {
    let mut p = world("m01-glide");
    let at = [5.5, G + 20.0, 5.5];
    for (vy, left) in [(-0.2, 1.0), (-0.8, 50.0)] {
        gliding(&mut p, at, [0.0, vy, 0.3]);
        p.s.life.vit.fall = 50.0;
        p.s.fall_flying_tick();
        assert_eq!(p.s.life.vit.fall, left, "vertical speed {vy}");
        assert!(p.s.proj_player.fall_flying);
    }
    gliding(&mut p, at, [0.0, -0.2, 0.3]);
    p.s.life.vit.fall = 50.0;
    p.s.slots[6] = None;
    p.s.fall_flying_tick();
    assert_eq!((p.s.life.vit.fall, p.s.proj_player.fall_flying), (1.0, false), "last tick of the flight");
}

/// Levitation, a mount, a climbable block end the flight; it does not start under them either. A
/// second start in flight stops it.
#[test]
fn what_ends_a_flight() {
    let mut p = world("m01-flight-end");
    let at = [5.5, G + 20.0, 5.5];
    gliding(&mut p, at, [0.0, -0.1, 0.3]);
    p.s.start_fall_flying();
    assert!(!p.s.proj_player.fall_flying, "started again in flight");
    gliding(&mut p, at, [0.0, -0.1, 0.3]);
    p.s.mobs.mounts.riding.vehicle = Some(i32::MAX);
    p.s.fall_flying_tick();
    assert!(!p.s.proj_player.fall_flying, "riding");
    p.s.start_fall_flying();
    assert!(!p.s.proj_player.fall_flying, "started while riding");
    p.s.mobs.mounts.riding.vehicle = None;
    set(&mut p, [5, Y + 20, 5], "minecraft:ladder");
    gliding(&mut p, at, [0.0, -0.1, 0.3]);
    p.s.fall_flying_tick();
    assert!(!p.s.proj_player.fall_flying, "in a ladder");
    set(&mut p, [5, Y + 20, 5], "minecraft:air");
    gliding(&mut p, at, [0.0, -0.1, 0.3]);
    assert!(p.s.give_player_effect("minecraft:levitation", 200, 0), "setup: levitation");
    p.s.fall_flying_tick();
    assert!(!p.s.proj_player.fall_flying, "levitating");
    p.s.start_fall_flying();
    assert!(!p.s.proj_player.fall_flying, "started while levitating");
}

/// Flying into a wall at 1.2 blocks per tick: 1.2 × 10 − 3 = 9 of damage, once for the same wall,
/// and a sound for the others only. Slower than 0.3, nothing; nor when the wall is only grazed.
#[test]
fn flying_into_a_wall_hurts() {
    let mut p = world("m01-wall");
    for y in 9..13 {
        for z in 0..12 {
            set(&mut p, [10, Y + y, z], "minecraft:stone");
        }
    }
    p.s.yaw = -90.0;
    p.s.pitch = 0.0;
    let at = [9.6, G + 10.0, 5.5];
    gliding(&mut p, at, [1.2, 0.0, 0.0]);
    let _ = p.take_events();
    p.s.fall_flying_tick();
    assert!((p.s.life.vit.health - 11.0).abs() < 1.0e-4, "health {}", p.s.life.vit.health);
    assert_eq!(last_damage(&p), Some("minecraft:fly_into_wall"));
    let own = heard(&p);
    assert!(own.iter().all(|s| !s.contains("fall")), "the player's own sound: {own:?}");
    // The client has not told its loss of speed yet: same wall, no second hit.
    p.s.life.vit.cooldown = 0;
    p.s.fall_flying_tick();
    assert!((p.s.life.vit.health - 11.0).abs() < 1.0e-4, "hurt twice by the same wall");
    for (movement, why) in [([0.25, 0.0, 0.0], "slow"), ([0.02, 0.0, 1.2], "along the wall")] {
        gliding(&mut p, at, movement);
        p.s.yaw = if movement[2] > 0.0 { 0.0 } else { -90.0 };
        p.s.fall_flying_tick();
        assert_eq!(p.s.life.vit.health, 20.0, "{why}");
    }
}

// ---------- Movement known on a mount ----------

/// A saddled horse at `at`, the player on it, and its entity id.
fn ridden_horse(p: &mut Probe, at: [f64; 3]) -> i32 {
    let mut horse = mob(p, Kind::Horse, at);
    horse.equipment[SADDLE] = stack("minecraft:saddle");
    horse.mount.passengers = [Passenger::Player(p.s.player_id)].into_iter().collect();
    horse.on_ground = true;
    let id = horse.id;
    p.s.add_mob(horse);
    place(p, [at[0], at[1] + 1.0, at[2]]);
    p.s.mobs.mounts.riding.vehicle = Some(id);
    p.s.mobs.mounts.riding.last_good = at;
    id
}

/// The displacement of the mount its client moved is the movement known of the pilot and of the
/// mount; the rotation packets that come with it do not erase it. Carried by a boat it does not
/// pilot, the player moves at the boat's speed, which has no limit; at a minecart's, 0.4 at most.
#[test]
fn known_movement_of_a_pilot_and_of_a_passenger() {
    let mut p = world("m01-known");
    let horse = ridden_horse(&mut p, [5.5, G, 5.5]);
    p.s.move_vehicle([5.7, G, 5.5], 0.0, 0.0, true);
    let near = |v: [f64; 3], x: f64| (v[0] - x).abs() < 1.0e-9 && v[1] == 0.0 && v[2] == 0.0;
    let known = p.s.player_known_movement();
    assert!(near(known, 0.2), "pilot: {known:?}");
    // What it throws takes that movement (thrown without force: nothing else).
    let ball = crate::projectiles::PKind::Snowball;
    let item = Stack { id: "minecraft:snowball".into(), count: 1, components: None };
    let mut thrown = crate::projectiles::Proj::new(ball, 900_000, p.s.pos, item);
    p.s.shoot_from_player(&mut thrown, 0.0, 0.0, 0.0, 0.0, 0.0);
    assert!(near(thrown.vel, 0.2), "thrown from the mount: {:?}", thrown.vel);
    let at = p.s.pos;
    p.s.proj_known_move(at);
    let m = p.s.mob_ref(horse).expect("horse");
    assert!(near(p.s.known_movement_of(m), 0.2), "mount: {:?}", p.s.known_movement_of(m));
    assert!(near(p.s.player_known_speed(), 0.2), "speed: {:?}", p.s.player_known_speed());
    p.s.mobs.mounts.riding.vehicle = None;
    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    for (kind, id, speed) in [(CKind::Boat(oak), 900_001, 1.5), (CKind::Rideable, 900_002, 0.4)] {
        let mut c = Cart::new(kind, id, [5.5, G, 9.5]);
        c.vel = [1.5, 0.0, 0.0];
        c.passengers = [Passenger::Mob(horse), Passenger::Player(p.s.player_id)].into_iter().collect();
        p.s.cart_add(c);
        p.s.pcart.vehicle = Some(id);
        assert_eq!(p.s.player_known_movement(), [speed, 0.0, 0.0], "{kind:?}");
    }
}

/// Berries hurt a mount by the movement its rider's client told, not by its own tick, which finds
/// it already in place.
#[test]
fn berries_hurt_a_steered_mount() {
    let mut p = world("m01-berries");
    set(&mut p, [5, Y, 5], "minecraft:sweet_berry_bush[age=3]");
    let horse = ridden_horse(&mut p, [5.5, G, 5.5]);
    let lost = |p: &mut Probe| {
        with_mob(p, horse, |s, m| {
            (m.health, m.old) = (m.max_health(), m.pos());
            s.mob_contacts(m);
            m.max_health() - m.health
        })
    };
    assert_eq!(lost(&mut p), 0.0, "still");
    p.s.proj_player.known_move = [0.2, 0.0, 0.0];
    assert_eq!(lost(&mut p), 1.0, "moving");
}

// ---------- Blocks the box touches ----------

/// Plate, tripwire and big dripleaf feel the player's box, not the block under its feet's centre.
#[test]
fn the_whole_box_presses_plates_wires_and_leaves() {
    let mut p = world("m01-plates");
    set(&mut p, [5, Y, 3], "minecraft:stone_pressure_plate");
    set(&mut p, [5, Y, 6], "minecraft:tripwire[attached=true]");
    set(&mut p, [5, Y, 9], "minecraft:big_dripleaf");
    // Feet over the cell x = 4, the box 0.1 over the cell x = 5.
    let step = |p: &mut Probe, y: f64, z: f64| {
        place(p, [4.8, G + y, z]);
        p.s.on_ground = true;
        p.s.vitals_tick();
    };
    step(&mut p, 0.0, 3.5);
    assert!(block(&p, [5, Y, 3]).contains("powered=true"), "{}", block(&p, [5, Y, 3]));
    step(&mut p, 0.0, 6.5);
    assert!(block(&p, [5, Y, 6]).contains("powered=true"), "{}", block(&p, [5, Y, 6]));
    step(&mut p, 0.9375, 9.5);
    assert!(block(&p, [5, Y, 9]).contains("tilt=unstable"), "{}", block(&p, [5, Y, 9]));
}

/// A plate feels every player of its world: it holds under a guest while the host is installed,
/// and a weighted plate counts both.
#[test]
fn plates_count_the_guests() {
    let mut p = world("m01-guest-plate");
    let plate = [5, Y, 3];
    set(&mut p, plate, "minecraft:light_weighted_pressure_plate");
    let (_packets, _link) = add_guest_with_packets(&mut p.s, "Guest", [5.5, G, 3.5]);
    place(&mut p, [9.5, G, 9.5]);
    p.s.as_player(Some(0), |s| s.vitals_tick());
    assert!(block(&p, plate).contains("power=1"), "{}", block(&p, plate));
    // Its release check runs in the world's ticks, the host installed, far from it.
    for _ in 0..25 {
        p.tick();
    }
    assert!(block(&p, plate).contains("power=1"), "released under the guest");
    p.s.pos = [5.5, G, 3.5];
    for _ in 0..25 {
        p.tick();
    }
    assert!(block(&p, plate).contains("power=2"), "host and guest: {}", block(&p, plate));
}

/// Suffocation takes 0.8 times the width the player has now, and never a sleeping player.
#[test]
fn suffocation_follows_the_size_and_spares_the_sleeper() {
    let mut p = world("m01-wall-eye");
    for y in 0..3 {
        set(&mut p, [5, Y + y, 5], "minecraft:stone");
    }
    let lost = |p: &mut Probe, x: f64, asleep: bool| {
        place(p, [x, G, 5.5]);
        p.s.life.vit.sleeping = asleep.then_some([5, Y, 5]);
        p.s.vitals_tick();
        p.s.life.vit.sleeping = None;
        20.0 - p.s.life.vit.health
    };
    assert_eq!(lost(&mut p, 4.8, false), 1.0, "eyes 0.2 from the wall, 0.24 on each side");
    assert_eq!(lost(&mut p, 5.5, false), 1.0, "in the wall, awake");
    assert_eq!(lost(&mut p, 5.5, true), 0.0, "in the wall, asleep");
    run(&mut p, "attribute @p minecraft:scale base set 0.5");
    p.s.vitals_tick();
    assert_eq!(p.s.player_dims().0, f64::from(0.6f32 * 0.5), "setup: half its size");
    assert_eq!(lost(&mut p, 4.8, false), 0.0, "0.12 on each side");
}

/// The wither rose reaches a creative player too.
#[test]
fn wither_rose_reaches_a_creative_player() {
    let mut p = world("m01-rose");
    set(&mut p, [5, Y, 5], "minecraft:wither_rose");
    p.s.game_mode = 1;
    place(&mut p, [5.5, G, 5.5]);
    p.s.vitals_tick();
    assert!(p.s.life.fx.has("minecraft:wither"));
}

/// The block stepped on acts before the blocks crossed: on magma in a berry bush, the magma hurts
/// and the thorns find the player already hurt.
#[test]
fn magma_burns_before_the_berries() {
    let mut p = world("m01-magma");
    set(&mut p, [5, Y - 1, 5], "minecraft:magma_block");
    set(&mut p, [5, Y, 5], "minecraft:sweet_berry_bush[age=3]");
    place(&mut p, [5.5, G, 5.5]);
    p.s.on_ground = true;
    p.s.mobs.player_vel = [0.0, -0.08, 0.0]; // its weight
    p.s.proj_player.known_move = [0.2, 0.0, 0.0];
    p.s.vitals_tick();
    assert_eq!((p.s.life.vit.health, last_damage(&p)), (19.0, Some("minecraft:hot_floor")));
}

/// Exhaustion in water: the horizontal distance with the eyes out, the whole of it with the eyes
/// in; none along a ladder, even sprinting on the ground.
#[test]
fn exhaustion_in_water_and_on_a_ladder() {
    let mut p = world("m01-exhaust");
    let tired = |p: &mut Probe, at: [f64; 3], d: [f64; 3], ground: bool| {
        place(p, at);
        p.s.on_ground = ground;
        p.s.life.vit.exhaustion = 0.0;
        p.s.after_move([at[0] - d[0], at[1] - d[1], at[2] - d[2]], ground);
        (f64::from(p.s.life.vit.exhaustion) * 1.0e4).round() / 1.0e4
    };
    set(&mut p, [5, Y, 5], "minecraft:water");
    let (at, d) = ([5.5, G + 0.1, 5.5], [0.3, -0.4, 0.0]);
    assert_eq!(tired(&mut p, at, d, false), 0.003, "eyes out of the water");
    set(&mut p, [5, Y + 1, 5], "minecraft:water");
    assert_eq!(tired(&mut p, at, d, false), 0.005, "eyes in the water");
    p.s.life.vit.sprinting = true;
    let run_by = [0.5, 0.0, 0.0];
    assert_eq!(tired(&mut p, [9.5, G, 9.5], run_by, true), 0.05, "sprinting");
    set(&mut p, [9, Y, 9], "minecraft:ladder");
    assert_eq!(tired(&mut p, [9.5, G, 9.5], run_by, true), 0.0, "sprinting at the foot of a ladder");
}

/// A mob climbs through an open trapdoor over a ladder of the same orientation, like the player.
#[test]
fn a_mob_climbs_through_a_trapdoor_over_a_ladder() {
    let mut p = world("m01-trapdoor");
    set(&mut p, [5, Y, 5], "minecraft:ladder[facing=north]");
    let z = mob(&mut p, Kind::Zombie, [5.5, G + 1.3, 5.5]);
    for (trapdoor, climbs) in
        [("facing=north,open=true", true), ("facing=south,open=true", false), ("facing=north,open=false", false)]
    {
        set(&mut p, [5, Y + 1, 5], &format!("minecraft:oak_trapdoor[half=top,{trapdoor}]"));
        assert_eq!(p.s.on_climbable(&z), climbs, "{trapdoor}");
    }
}

/// The equines, both ghasts and the phantom climb nothing: neither a ladder nor a trapdoor over it.
#[test]
fn equines_ghasts_and_phantoms_never_climb() {
    let mut p = world("m01-no-climb");
    set(&mut p, [5, Y, 5], "minecraft:ladder[facing=north]");
    set(&mut p, [5, Y + 1, 5], "minecraft:oak_trapdoor[half=top,facing=north,open=true]");
    let never = [
        Kind::Horse,
        Kind::Donkey,
        Kind::Mule,
        Kind::Llama,
        Kind::TraderLlama,
        Kind::SkeletonHorse,
        Kind::ZombieHorse,
        Kind::Camel,
        Kind::CamelHusk,
        Kind::Ghast,
        Kind::HappyGhast,
        Kind::Phantom,
    ];
    for dy in [0.1, 1.3] {
        for (kinds, climbs) in [(&never[..], false), (&[Kind::Zombie, Kind::Pig, Kind::Strider][..], true)] {
            for &kind in kinds {
                let m = mob(&mut p, kind, [5.5, G + dy, 5.5]);
                assert_eq!(p.s.on_climbable(&m), climbs, "{kind:?} at {dy}");
            }
        }
    }
}

/// The wither is stuck in nothing, the spiders not in a web; any other mob everywhere.
#[test]
fn who_is_stuck_in_a_block() {
    let mut p = world("m01-stuck");
    for block in ["minecraft:powder_snow", "minecraft:sweet_berry_bush[age=0]", "minecraft:cobweb"] {
        set(&mut p, [5, Y, 5], block);
        for kind in [Kind::Zombie, Kind::Spider, Kind::CaveSpider, Kind::Wither] {
            let mut m = mob(&mut p, kind, [5.5, G + 0.1, 5.5]);
            m.fall_distance = 10.0;
            p.s.tick_mob(&mut m);
            let free = kind == Kind::Wither || (kind != Kind::Zombie && block == "minecraft:cobweb");
            assert_eq!((m.stuck == [0.0; 3], m.fall_distance != 0.0), (free, free), "{kind:?} in {block}");
        }
    }
}

/// Slow falling and levitation forget a mob's fall at every tick; the first lets it sink by a
/// hundredth of a block more each tick, the second lifts it.
#[test]
fn mobs_float_under_slow_falling_and_levitation() {
    let mut p = world("m01-float");
    for (effect, gained) in
        [(None, -0.08), (Some("minecraft:slow_falling"), -0.01), (Some("minecraft:levitation"), 0.05 * 3.0 * 0.2)]
    {
        let mut z = mob(&mut p, Kind::Zombie, [5.5, G + 20.0, 5.5]);
        z.no_ai = false;
        z.fall_distance = 10.0;
        if let Some(id) = effect {
            p.s.give_mob_effect(&mut z, id, 200, 2);
        }
        p.s.tick_mob(&mut z);
        assert_eq!(z.fall_distance == 0.0, effect.is_some(), "{effect:?}: fall of {}", z.fall_distance);
        assert!((z.vel[1] - gained * f64::from(0.98f32)).abs() < 1.0e-9, "{effect:?}: {}", z.vel[1]);
    }
}

/// A mob reaching shallow water by less than a block a tick reads it where it lands: unhurt.
#[test]
fn a_mob_landing_in_shallow_water_is_unhurt() {
    let mut p = world("m01-shallow");
    for (block, hurt) in [("minecraft:water", false), ("minecraft:air", true)] {
        set(&mut p, [5, Y, 5], block);
        let mut z = mob(&mut p, Kind::Zombie, [5.5, G + 0.92, 5.5]);
        z.fall_distance = 10.0;
        p.s.mob_move(&mut z, [0.0, -0.95, 0.0]);
        p.s.inside_blocks(&mut crate::inside_blocks::Who::Mob(&mut z));
        assert!(z.on_ground && z.fall_distance == 0.0, "setup: landed in {block}");
        assert_eq!(z.health < z.max_health(), hurt, "{block}");
    }
}

/// A mount lands when its pilot's client says so, even exactly on the ground (no collision in the
/// replay): its rider is hurt by that very packet. Still in the air for the client, it does not.
#[test]
fn a_piloted_mount_lands_when_its_client_says() {
    let mut p = world("m01-pilot-lands");
    let mut camel = p.s.new_mob(Kind::Camel, [5.5, G + 0.5, 5.5], 0.0);
    camel.equipment[SADDLE] = stack("minecraft:saddle");
    let id = camel.id;
    p.s.add_mob(camel);
    assert!(with_mob(&mut p, id, |s, m| s.player_start_riding(m)), "setup: mounted");
    p.s.tick_passengers(id);
    for on_ground in [false, true] {
        p.s.teleport = None;
        p.s.life.vit.health = 20.0;
        p.s.mobs.mounts.riding.last_good = [5.5, G + 0.5, 5.5];
        with_mob(&mut p, id, |_, m| {
            m.set_pos([5.5, G + 0.5, 5.5]);
            (m.on_ground, m.fall_distance) = (false, 12.0);
        });
        p.s.move_vehicle([5.5, G, 5.5], 0.0, 0.0, on_ground);
        assert_eq!(p.s.life.vit.health < 20.0, on_ground, "on the ground: {on_ground}");
        let fall = p.s.mob_ref(id).expect("camel").fall_distance;
        assert_eq!(fall, if on_ground { 0.0 } else { 12.5 });
    }
}

/// A refused movement sends the player back, but it still lands if it said it was on the ground.
#[test]
fn a_refused_movement_still_lands() {
    let mut p = world("m01-refused");
    p.s.loaded = true;
    let at = [5.5, G + 0.5, 5.5];
    for (on_ground, health) in [(false, 20.0), (true, 13.0)] {
        place(&mut p, at);
        p.s.teleport = None;
        p.s.life.vit.fall = 10.0;
        p.s.on_move(Some([5.5, G - 1.5, 5.5]), None, on_ground, false);
        assert!(p.s.teleport.is_some() && p.s.pos == at, "setup: refused");
        // On the ground either way: the movement replayed up to there met it.
        assert_eq!((p.s.life.vit.health, p.s.on_ground), (health, true), "said on the ground: {on_ground}");
    }
}

/// The movement that leaves the water does not count in the fall, the next one does.
#[test]
fn leaving_the_water_starts_the_fall_afterwards() {
    let mut p = world("m01-out-of-water");
    set(&mut p, [5, Y + 3, 5], "minecraft:water");
    // The head in the water, then just under it.
    place(&mut p, [5.5, G + 1.3, 5.5]);
    p.s.vitals_tick();
    for (down, fall) in [(0.3, 0.0), (0.25, 0.25)] {
        let before = p.s.pos;
        p.s.pos[1] -= down;
        p.s.after_move(before, false);
        assert_eq!(p.s.life.vit.fall, fall, "after going down by {down}");
        p.s.vitals_tick();
    }
}

/// A fast fall through an End portal is forgotten, through a Nether portal only when it acts at
/// once.
#[test]
fn portals_forget_a_fast_fall() {
    let mut p = world("m01-portals");
    let (from, d) = ([5.5, G + 1.5, 5.5], [0.0, -1.5, 0.0]);
    let forgets = |p: &mut Probe, block: &str| {
        if self::block(p, [5, Y, 5]) != self::block_named(p, block) {
            set(p, [5, Y, 5], block);
        }
        p.s.life.vit.fall = 10.0;
        p.s.pos = [from[0] + d[0], from[1] + d[1], from[2] + d[2]];
        let way = crate::inside_blocks::Move::straight(from, p.s.pos);
        p.s.player_crossed_by_fall(&[way]);
        p.s.life.vit.fall == 0.0
    };
    assert!(forgets(&mut p, "minecraft:end_portal"));
    assert!(forgets(&mut p, "minecraft:end_gateway"));
    assert!(!forgets(&mut p, "minecraft:air"));
    assert!(!forgets(&mut p, "minecraft:nether_portal"));
    run(&mut p, "gamerule players_nether_portal_default_delay 0");
    assert!(forgets(&mut p, "minecraft:nether_portal"));
}

/// No critical hit from a trapdoor that serves as a ladder, nor blinded; one while gliding through
/// vines.
#[test]
fn what_prevents_a_critical_hit() {
    let mut p = world("m01-crit");
    let crit = |p: &mut Probe| {
        p.s.life.vit.fall = 1.0;
        p.s.mobs.attack_ticker = 100;
        let mut swing = p.s.player_swing_start(crate::ench_fx::Side::Player).expect("swing");
        p.s.player_swing_aim(&mut swing);
        swing.crit
    };
    let at = [5.5, G + 1.3, 5.5];
    place(&mut p, at);
    assert!(crit(&mut p), "in the open");
    set(&mut p, [5, Y, 5], "minecraft:ladder[facing=north]");
    set(&mut p, [5, Y + 1, 5], "minecraft:oak_trapdoor[half=top,facing=north,open=true]");
    assert!(!crit(&mut p), "on a trapdoor over a ladder");
    set(&mut p, [5, Y + 1, 5], "minecraft:vine[south=true]");
    assert!(!crit(&mut p), "on vines");
    gliding(&mut p, at, [0.0, -0.8, 0.0]);
    assert!(crit(&mut p), "gliding through vines");
    p.s.proj_player.fall_flying = false;
    set(&mut p, [5, Y + 1, 5], "minecraft:air");
    assert!(p.s.give_player_effect("minecraft:blindness", 200, 0));
    assert!(!crit(&mut p), "blinded");
}
