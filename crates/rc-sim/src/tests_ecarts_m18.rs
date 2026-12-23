//! Shulker boxes whose lid opens (entities pushed, supports, redstone, suffocation), End crystals
//! pushed by pistons, blocks met by a pushed armor stand. Fresh flat world, grass top at −60
//! (26.3 version data mandatory).

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;

use crate::blocks::probe::Probe;
use crate::decoration::{DKind, kind_of};
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};
use crate::tests_g3f13::{finish, open};

type P = [i32; 3];

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

fn game_ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1.0e-5, "{what}: {got} instead of {want}");
}

/// A shulker box at `at`, its lid towards `facing`.
fn shulker_box(p: &mut Probe, at: P, facing: &str) {
    cmd(p, &format!("setblock {} {} {} minecraft:white_shulker_box[facing={facing}]", at[0], at[1], at[2]));
}

/// A viewer opens (`true`) or closes the box at `at`.
fn lid(p: &mut Probe, at: P, open: bool) {
    p.s.shulker_lid_event(at, i32::from(open));
}

fn block_name(p: &Probe, at: P) -> String {
    p.s.state_name(p.s.get(at)).to_owned()
}

fn powered(p: &Probe, at: P) -> bool {
    p.s.view().get_bool(p.s.get(at), PropKey::Powered)
}

fn stand(p: &Probe, z: f64) -> (i32, [f64; 3]) {
    p.s.entities
        .values()
        .flat_map(|l| l.iter())
        .filter(|(_, e)| kind_of(e) == Some(DKind::Stand))
        .filter_map(|(id, e)| Some((*id, crate::nbtio::f64s::<3>(e.get("Pos"))?)))
        .find(|(_, pos)| (pos[2] - z).abs() < 0.01)
        .expect("armor stand")
}

/// A piston facing east at (60, -60, z), powered: its head sweeps the cell (61, -60, z).
fn powered_piston(p: &mut Probe, z: i32) {
    cmd(p, &format!("setblock 60 -60 {z} minecraft:piston[facing=east]"));
    cmd(p, &format!("setblock 59 -60 {z} minecraft:redstone_block"));
}

/// The lid lifts what stands on it, 0.11 per tick over the ten ticks of its opening, twice as fast
/// as its own shape rises: a motionless cow, a crystal and a minecart without weight end 1.1
/// higher; what falls back rests on the open lid, half a block above the box. Before: the opening
/// moved nothing, and nothing was held above the closed box.
#[test]
fn an_opening_box_lifts_what_stands_on_it() {
    let (mut p, dir) = open("m18-lift");
    let boxes: Vec<P> = [20, 24, 28, 32, 36].map(|x| [x, -60, 0]).to_vec();
    for &b in &boxes {
        shulker_box(&mut p, b, "up");
    }
    cmd(&mut p, "summon minecraft:cow 20.5 -59 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:end_crystal 24.5 -59 0.5");
    cmd(&mut p, "summon minecraft:minecart 28.5 -59 0.5 {NoGravity:1b}");
    cmd(&mut p, "summon minecraft:armor_stand 32.5 -59 0.5");
    cmd(&mut p, "summon minecraft:item 36.5 -59 0.5 {Item:{id:\"minecraft:stone\",count:1},PickupDelay:32767}");
    game_ticks(&mut p, 2);
    for &b in &boxes {
        lid(&mut p, b, true);
    }
    game_ticks(&mut p, 1);
    // Too low to stay in the way of the lid, which overtakes it later, as in the game.
    close(p.s.life.drops[0].pos[1], -58.89, "item, at the first step");
    game_ticks(&mut p, 40);
    close(p.s.mobs.of_kind(Kind::Cow).next().expect("cow").pos()[1], -57.9, "cow");
    close(p.s.mobs.end.crystals[0].pos[1], -57.9, "crystal");
    close(p.s.carts.list.iter().flatten().next().expect("minecart").pos[1], -57.9, "minecart");
    close(stand(&p, 0.5).1[1], -58.5, "armor stand on the open lid");
    // Closed again: the shape goes back to the block alone.
    lid(&mut p, boxes[3], false);
    game_ticks(&mut p, 40);
    close(stand(&p, 0.5).1[1], -59.0, "armor stand on the closed box");
    finish(p, dir);
}

/// What ignores collisions is placed as is and what hangs falls: a weightless stand goes through
/// the ceiling its neighbour stops at, a painting drops, a marker stand stays. An arrow stuck in
/// the way falls once pushed. A shulker is never lifted, it teleports.
#[test]
fn an_opening_box_follows_each_entity_s_own_rule() {
    let (mut p, dir) = open("m18-rules");
    for x in [20, 24, 28, 32, 36] {
        shulker_box(&mut p, [x, -60, 0], "up");
    }
    for x in [20, 24] {
        // Just above a small stand's head: 0.0125 of room.
        cmd(&mut p, &format!("setblock {x} -58 0 minecraft:stone"));
    }
    cmd(&mut p, "summon minecraft:armor_stand 20.5 -59 0.5 {NoGravity:1b,Small:1b}");
    cmd(&mut p, "summon minecraft:armor_stand 24.5 -59 0.5 {Small:1b}");
    cmd(&mut p, "summon minecraft:armor_stand 28.5 -59 0.5 {Marker:1b,NoGravity:1b}");
    cmd(&mut p, "summon minecraft:shulker 32.5 -59 0.5 {PersistenceRequired:1b}");
    let id = p.s.proj_new_id();
    let item = Stack { id: "minecraft:arrow".into(), count: 1, components: None };
    let mut arrow = Proj::new(PKind::Arrow, id, [36.5, -58.95, 0.5], item);
    arrow.kept.update(|k| k.no_gravity = true);
    (arrow.in_ground, arrow.last_state) = (true, Some(p.s.air()));
    p.s.proj_add(arrow);
    let height = |p: &Probe, x: f64| {
        let at = |e: &rc_proto::nbt::Nbt| crate::nbtio::f64s::<3>(e.get("Pos")).filter(|q| (q[0] - x).abs() < 0.01);
        p.s.entities.values().flat_map(|l| l.iter()).find_map(|(_, e)| at(e)).expect("armor stand")[1]
    };
    for x in [20, 24, 28, 32, 36] {
        lid(&mut p, [x, -60, 0], true);
    }
    game_ticks(&mut p, 10);
    close(height(&p, 20.5), -57.9, "weightless stand, through the ceiling");
    assert!(height(&p, 24.5) < -58.98, "stand stopped by the ceiling: {}", height(&p, 24.5));
    close(height(&p, 28.5), -59.0, "marker stand");
    let y = p.s.mobs.of_kind(Kind::Shulker).next().expect("shulker").pos()[1];
    assert_eq!(y, y.floor(), "a shulker is not lifted");
    let arrow = p.s.proj.list.iter().find(|q| q.id == id).expect("arrow");
    assert!(!arrow.in_ground && arrow.pos[1] > -58.9, "the pushed arrow comes loose: {}", arrow.pos[1]);
    finish(p, dir);
}

/// Open, a box only supports on the face opposite its lid: at the first step of the lid the torch
/// on top, the ladder on its side and the repeater fall, while the lantern under it and the carpet
/// on top (which wants no face) stay; closed again, it supports as before. Before: everything
/// stayed.
#[test]
fn an_open_box_only_supports_behind_its_lid() {
    let (mut p, dir) = open("m18-support");
    let set = |p: &mut Probe, at: P, block: &str| {
        cmd(p, &format!("setblock {} {} {} minecraft:{block}", at[0], at[1], at[2]));
    };
    let (torch, carpet, repeater) = ([20, -56, 0], [24, -56, 0], [28, -56, 0]);
    for x in [20, 24, 28] {
        shulker_box(&mut p, [x, -57, 0], "up");
    }
    set(&mut p, torch, "torch");
    set(&mut p, [21, -57, 0], "ladder[facing=east]");
    set(&mut p, [20, -58, 0], "lantern[hanging=true]");
    set(&mut p, carpet, "white_carpet");
    set(&mut p, repeater, "repeater");
    // The lid on a side: snow above loses its full face, a torch behind the box keeps it.
    shulker_box(&mut p, [32, -57, 0], "east");
    set(&mut p, [32, -56, 0], "snow");
    set(&mut p, [31, -57, 0], "wall_torch[facing=west]");
    for x in [20, 24, 28, 32] {
        lid(&mut p, [x, -57, 0], true);
    }
    game_ticks(&mut p, 1);
    for (at, name) in [(torch, "torch"), ([21, -57, 0], "ladder"), (repeater, "repeater"), ([32, -56, 0], "snow")] {
        assert_eq!(block_name(&p, at), "minecraft:air", "{name}");
    }
    assert_eq!(block_name(&p, [20, -58, 0]), "minecraft:lantern");
    assert_eq!(block_name(&p, carpet), "minecraft:white_carpet");
    assert_eq!(block_name(&p, [31, -57, 0]), "minecraft:wall_torch");
    lid(&mut p, [20, -57, 0], false);
    game_ticks(&mut p, 10);
    set(&mut p, torch, "torch");
    game_ticks(&mut p, 1);
    assert_eq!(block_name(&p, torch), "minecraft:torch", "closed, the box supports again");
    finish(p, dir);
}

/// An open box is no longer a full block: the power of a repeater stops at it, and comes back when
/// it is closed. Before: the lamp behind it stayed lit.
#[test]
fn an_open_box_does_not_conduct_redstone() {
    let (mut p, dir) = open("m18-conduct");
    let (at, lamp) = ([40, -60, 0], [41, -60, 0]);
    shulker_box(&mut p, at, "up");
    cmd(&mut p, "setblock 41 -60 0 minecraft:redstone_lamp");
    cmd(&mut p, "setblock 39 -60 0 minecraft:repeater[facing=west]");
    cmd(&mut p, "setblock 38 -60 0 minecraft:redstone_block");
    let lit = |p: &Probe| p.s.view().get_bool(p.s.get(lamp), PropKey::Lit);
    game_ticks(&mut p, 10);
    assert!(lit(&p), "lamp powered through the closed box");
    lid(&mut p, at, true);
    game_ticks(&mut p, 20);
    assert!(!lit(&p), "lamp powered through the open box");
    lid(&mut p, at, false);
    game_ticks(&mut p, 20);
    assert!(lit(&p), "lamp powered again through the box closed again");
    finish(p, dir);
}

/// From its opening event until it is closed again, a box suffocates nobody.
#[test]
fn only_a_closed_box_suffocates() {
    let (mut p, dir) = open("m18-suffocate");
    let at = [40, -60, 0];
    shulker_box(&mut p, at, "up");
    let inside = |p: &Probe| p.s.in_wall([40.5, -59.5, 0.5], 0.6);
    assert!(inside(&p), "closed");
    lid(&mut p, at, true);
    assert!(!inside(&p), "opening, before the lid moves");
    game_ticks(&mut p, 12);
    assert!(!inside(&p), "open");
    lid(&mut p, at, false);
    game_ticks(&mut p, 5);
    assert!(!inside(&p), "closing");
    game_ticks(&mut p, 6);
    assert!(inside(&p), "closed again");
    // Broken while open, then placed again: closed.
    lid(&mut p, at, true);
    game_ticks(&mut p, 3);
    cmd(&mut p, "setblock 40 -60 0 minecraft:air");
    shulker_box(&mut p, at, "up");
    assert!(inside(&p) && p.s.bs.lids.is_empty(), "a new box starts closed");
    finish(p, dir);
}

/// Packets that tell the crystal's position, and those that tell its velocity.
fn crystal_packets(p: &Probe, id: i32) -> (usize, usize) {
    p.take_events().iter().fold((0, 0), |(place, speed), e| match e {
        Event::Entity(EntityEvent::Move(m)) if m.id == id => (place + 1, speed),
        Event::Entity(EntityEvent::Sync(s)) if s.id == id => (place + 1, speed),
        Event::Entity(EntityEvent::Motion { id: i, .. }) if *i == id => (place, speed + 1),
        _ => (place, speed),
    })
}

/// A piston pushes an End crystal out of its head's way, without a packet (the client replays the
/// push); its next send, a burst here, carries the position along with the velocity. A wall stops
/// it. Before: pistons ignored crystals.
#[test]
fn a_piston_pushes_an_end_crystal() {
    let (mut p, dir) = open("m18-crystal");
    p.s.sent.insert((3, 0));
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 0.5");
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 8.5");
    cmd(&mut p, "setblock 63 -60 8 minecraft:stone");
    // Two blocks tall and wide, it presses the plate it is pushed onto, and holds it.
    cmd(&mut p, "setblock 63 -60 0 minecraft:oak_pressure_plate");
    game_ticks(&mut p, 2);
    let id = p.s.mobs.end.crystals[0].id;
    let _ = p.take_events();
    powered_piston(&mut p, 0);
    powered_piston(&mut p, 8);
    game_ticks(&mut p, 5);
    close(p.s.mobs.end.crystals[0].pos[0], 63.01, "crystal out of the extended head");
    close(p.s.mobs.end.crystals[1].pos[0], 62.0, "crystal against the wall");
    assert_eq!(crystal_packets(&p, id), (0, 0), "the push itself sends nothing");
    game_ticks(&mut p, 40);
    assert!(powered(&p, [63, -60, 0]), "plate held by the crystal");
    let _ = p.take_events();
    let c = &mut p.s.mobs.end.crystals[0];
    c.vel = [0.25, 0.0, 0.0];
    c.track.needs_sync = true;
    game_ticks(&mut p, 1);
    assert_eq!(crystal_packets(&p, id), (1, 1), "position and velocity together");
    game_ticks(&mut p, 5);
    assert_eq!(crystal_packets(&p, id), (0, 0), "then nothing more");
    close(p.s.mobs.end.crystals[0].pos[0], 63.01, "its velocity never moves it");
    finish(p, dir);
}

/// Where crystal `id` is announced, and how fast, to a client that loses its chunk then gets it
/// back.
fn announced_again(p: &mut Probe, id: i32) -> ([f64; 3], [f64; 3]) {
    p.s.sent.remove(&(3, 0));
    game_ticks(p, 1);
    p.s.sent.insert((3, 0));
    let _ = p.take_events();
    game_ticks(p, 1);
    let events = p.take_events();
    let mut adds = events.iter().filter_map(|e| match e {
        Event::Entity(EntityEvent::Add(a)) if a.id == id => Some((a.pos, a.velocity)),
        _ => None,
    });
    let first = adds.next().expect("crystal announced");
    assert!(adds.next().is_none(), "announced once");
    first
}

/// A push is not sent: who starts seeing the crystal afterwards is shown the place where it was
/// last sent. A burst sends it, even while nobody sees it: the next one is shown the new place and
/// velocity. Before: a burst nobody saw left the old place and velocity.
#[test]
fn a_newcomer_is_shown_a_crystal_where_it_was_last_sent() {
    let (mut p, dir) = open("m18-announce");
    p.s.sent.insert((3, 0));
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 0.5");
    game_ticks(&mut p, 2);
    let id = p.s.mobs.end.crystals[0].id;
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 5);
    close(p.s.mobs.end.crystals[0].pos[0], 63.01, "crystal pushed");
    close(announced_again(&mut p, id).0[0], 62.0, "place shown after the push");
    let burst = |p: &mut Probe| p.s.crystals_blast_push([63.0, -59.5, 3.5], 4.0, 1.0);
    burst(&mut p);
    game_ticks(&mut p, 1);
    let (pos, speed) = announced_again(&mut p, id);
    close(pos[0], 63.01, "place shown after the burst");
    assert_eq!(speed, p.s.mobs.end.crystals[0].vel, "velocity shown after the burst");
    assert!(speed[2] < 0.0, "{speed:?}");
    // Pushed again, then caught in a burst while nobody sees it.
    p.s.crystal_piston_move(id, [0.4, 0.0, 0.0]);
    close(announced_again(&mut p, id).0[0], 63.01, "place shown after the second push");
    p.s.sent.remove(&(3, 0));
    game_ticks(&mut p, 1);
    burst(&mut p);
    let (pos, speed) = announced_again(&mut p, id);
    close(pos[0], 63.41, "place shown after the burst nobody saw");
    assert_eq!(speed, p.s.mobs.end.crystals[0].vel, "velocity shown after the burst nobody saw");
    finish(p, dir);
}

/// A crystal pushed by a piston into a Nether portal goes through at once: it leaves this world
/// with a single removal and a single copy arrives on the other side. The new portal there is just as
/// wide as the crystal, which finds no free place in it and stands before it; put back in it, it
/// does not return: each touch renews its return delay.
#[test]
fn a_crystal_pushed_into_a_portal_goes_through_once() {
    let (mut p, dir) = open("m18-portal");
    p.s.sent.insert((3, 0));
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 0.5");
    // Interior three wide and three high: the crystal, two wide, stands over its three columns.
    cmd(&mut p, "fill 63 -61 -2 63 -57 2 minecraft:obsidian");
    cmd(&mut p, "fill 63 -60 -1 63 -58 1 minecraft:nether_portal[axis=z]");
    game_ticks(&mut p, 3);
    assert_eq!(block_name(&p, [63, -60, 0]), "minecraft:nether_portal", "portal built");
    let (id, uuid) = (p.s.mobs.end.crystals[0].id, p.s.mobs.end.crystals[0].uuid);
    let _ = p.take_events();
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 5);
    let copies = |p: &mut Probe| {
        let here = p.s.mobs.end.crystals.iter().filter(|c| c.uuid == uuid).count();
        let there = p.s.in_world(crate::dims::NETHER, |w| w.mobs.end.crystals.iter().filter(|c| c.uuid == uuid).count());
        (here, there)
    };
    assert_eq!(copies(&mut p), (0, 1), "gone through");
    let removals = |p: &Probe| {
        let gone = |e: &Event| matches!(e, Event::Entity(EntityEvent::Remove(ids)) if ids.contains(&id));
        p.take_events().iter().filter(|e| gone(e)).count()
    };
    assert_eq!(removals(&p), 1, "one removal");
    p.s.in_world(crate::dims::NETHER, |w| {
        let c = &mut w.mobs.end.crystals[0];
        c.pos[0] += 1.5;
        let at = c.block_pos();
        assert_eq!(w.state_name(w.get(at)), "minecraft:nether_portal", "back in the portal");
    });
    game_ticks(&mut p, 20);
    let delay = p.s.dims.ents.get(&id).map(|e| e.cooldown);
    assert!(delay >= Some(299), "return delay renewed by the arrival portal: {delay:?}");
    game_ticks(&mut p, 300);
    assert_eq!((copies(&mut p), removals(&p)), ((0, 1), 0), "it stays on the other side");
    finish(p, dir);
}

/// A crystal pushed against a cactus is hurt by it, so it explodes, like the one it touches at
/// rest.
#[test]
fn a_crystal_pushed_into_a_cactus_explodes() {
    let (mut p, dir) = open("m18-cactus");
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 0.5");
    cmd(&mut p, "setblock 63 -61 0 minecraft:sand");
    cmd(&mut p, "setblock 63 -60 0 minecraft:cactus");
    game_ticks(&mut p, 5);
    assert_eq!(p.s.mobs.end.crystals.iter().filter(|c| !c.removed).count(), 1, "beside the cactus");
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 5);
    assert_eq!(p.s.mobs.end.crystals.iter().filter(|c| !c.removed).count(), 0, "pushed into it");
    finish(p, dir);
}

/// The aim that items and the brush read on the server hits the raised lid, on its own face:
/// looking down at the near side of an open box, its side is hit, and the top of the box when it is
/// closed. A gaze that never enters the box's own cell passes over it either way, lid included: the
/// game only tests the shapes of the cells the gaze crosses.
#[test]
fn the_aim_hits_the_raised_lid() {
    let (mut p, dir) = open("m18-aim");
    let at = [2, -60, 0];
    shulker_box(&mut p, at, "up");
    cmd(&mut p, "setblock 4 -59 0 minecraft:stone");
    let (up, west) = (1, 4);
    // Eyes 1.62 above the feet, looking east, 19 degrees down: at x = 2, 58.9 below zero.
    (p.s.yaw, p.s.pitch) = (-90.0, 19.0);
    assert_eq!(p.s.pov_hit(false), Some((at, up)), "closed: the top");
    lid(&mut p, at, true);
    game_ticks(&mut p, 12);
    p.s.pos = [0.5, -60.0, 0.5];
    assert_eq!(p.s.pov_hit(false), Some((at, west)), "open: the side of the lid");
    // Level, eyes a quarter of a block above the box: the lid is in the way, not its cell.
    (p.s.pos[1], p.s.pitch) = (-58.75 - 1.62, 0.0);
    assert_eq!(p.s.pov_hit(false), Some(([4, -59, 0], west)), "over the box");
    finish(p, dir);
}

/// A door placed beside a full block hangs from it; an open shulker box is no longer one. Before:
/// it still counted.
#[test]
fn a_door_does_not_hang_from_an_open_box() {
    use crate::blocks::Dir;
    use crate::blocks::placement::{PlaceCtx, Placer, PlacementRules};
    let (mut p, dir) = open("m18-hinge");
    let at = [21, -60, 0];
    shulker_box(&mut p, at, "up");
    // Facing north, clicked on its left half: without a neighbour, hinge on the left.
    let ctx = PlaceCtx {
        face: Dir::Up,
        at: [20.2, -60.0, 0.5],
        pos: [20, -60, 0],
        replace_clicked: false,
        horizontal: Dir::North,
        nearest: [Dir::North, Dir::Down, Dir::East, Dir::West, Dir::Up, Dir::South],
        item: "minecraft:oak_door".into(),
        placer: Placer { yaw: 180.0, pitch: 0.0, sneaking: false, hit_inside: false, game_master: false },
    };
    assert_eq!(p.s.door_hinge(&ctx), "right", "closed box on the right");
    lid(&mut p, at, true);
    game_ticks(&mut p, 3);
    assert_eq!(p.s.door_hinge(&ctx), "left", "open box");
    finish(p, dir);
}

/// The tripwire and the fire a push crosses act on the stand at the push itself, like the plate and
/// the cobweb below.
#[test]
fn a_stand_pushed_into_a_tripwire_and_a_fire_feels_them_at_the_push() {
    let (mut p, dir) = open("m18-stand-wire");
    cmd(&mut p, "setblock 42 -60 0 minecraft:tripwire");
    cmd(&mut p, "setblock 42 -61 4 minecraft:netherrack");
    cmd(&mut p, "setblock 42 -60 4 minecraft:fire");
    cmd(&mut p, "summon minecraft:armor_stand 41.5 -60 0.5");
    cmd(&mut p, "summon minecraft:armor_stand 41.5 -60 4.5");
    game_ticks(&mut p, 2);
    let (on_wire, in_fire) = (stand(&p, 0.5).0, stand(&p, 4.5).0);
    let fire = |p: &Probe| p.s.deco_nbt(in_fire).and_then(|e| crate::nbtio::int(e, "Fire")).unwrap_or(0);
    assert!(!powered(&p, [42, -60, 0]) && fire(&p) <= 0, "out of reach before the push");
    p.s.deco_piston_move(on_wire, [0.4, 0.0, 0.0]);
    assert!(powered(&p, [42, -60, 0]), "wire pulled by the push");
    p.s.deco_piston_move(in_fire, [0.4, 0.0, 0.0]);
    assert!(fire(&p) > 0, "lit by the push: {}", fire(&p));
    finish(p, dir);
}

/// The blocks a push crosses act on an armor stand at the push itself, not at its next tick: the
/// plate goes down, the cobweb catches it; the next push is not slowed by the web but clears it.
/// Before: nothing until the stand's own tick.
#[test]
fn a_stand_pushed_onto_a_plate_presses_it_at_the_push() {
    let (mut p, dir) = open("m18-stand-plate");
    cmd(&mut p, "setblock 42 -60 0 minecraft:oak_pressure_plate");
    cmd(&mut p, "setblock 42 -60 4 minecraft:cobweb");
    cmd(&mut p, "summon minecraft:armor_stand 41.5 -60 0.5");
    cmd(&mut p, "summon minecraft:armor_stand 41.5 -60 4.5");
    game_ticks(&mut p, 2);
    let (on_plate, in_web) = (stand(&p, 0.5).0, stand(&p, 4.5).0);
    p.s.deco_piston_move(on_plate, [0.4, 0.0, 0.0]);
    assert!(powered(&p, [42, -60, 0]), "plate pressed by the push");
    p.s.deco_piston_move(in_web, [0.4, 0.0, 0.0]);
    p.s.deco_launch(in_web, 0, 0.3);
    p.s.time += 1;
    p.s.deco_piston_move(in_web, [0.4, 0.0, 0.0]);
    close(stand(&p, 4.5).1[0], 42.3, "a cobweb does not slow a push");
    let speed = p.s.deco_nbt(in_web).and_then(|e| crate::nbtio::motion(e.get("Motion"))).unwrap_or_default();
    assert_eq!(speed[0], 0.0, "caught in the cobweb, the pushed stand loses its speed");
    finish(p, dir);
}

/// A vex only passes through blocks during its own tick: the wall in front of the piston stops it.
/// Before: it was pushed into the wall.
#[test]
fn a_wall_stops_a_vex_pushed_by_a_piston() {
    let (mut p, dir) = open("m18-vex");
    cmd(&mut p, "summon minecraft:vex 61.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    for y in [-60, -59] {
        cmd(&mut p, &format!("setblock 62 {y} 0 minecraft:stone"));
    }
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 5);
    close(p.s.mobs.of_kind(Kind::Vex).next().expect("vex").pos()[0], 61.8, "vex stopped by the wall");
    finish(p, dir);
}
