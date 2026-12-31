//! What a guest is told as it arrives, packet by packet, and what the players are told of each
//! other's moves: gaps the comparison of both servers' packets showed (`tools/compare`, network).

use rc_client::{EntityEvent, Event};
use rc_proto::Reader;
use rc_packets::entity::{DamageEvent, Delta, Meta, Move};
use rc_packets::waypoint::{WaypointOp, WaypointPos};

use super::tests_g3f05::{
    FLOOR, G, T, body, drain, guest_packets, host_sound_ids, id_of, ids, join, motion_bodies, motion_body, open, publish, server_tick,
    sound_details, sound_id, sound_ids,
};
use crate::mobs::track::{PlayerPlace, PlayerTracker};

/// Position of the guest of seat `seat`.
fn place(t: &T, seat: usize) -> [f64; 3] {
    t.s.lan.as_ref().and_then(|l| l.guests[seat].ctx.as_ref()).expect("a guest").pos
}

/// The packets a guest receives as it joins, up to its first chunks, by name.
fn arrival(t: &T, packets: &[Vec<u8>]) -> Vec<&'static str> {
    let i = ids(t);
    let names = [
        (i.login, "login"),
        (i.update_tags, "tags"),
        (i.change_difficulty, "difficulty"),
        (i.abilities, "abilities"),
        (i.set_held_slot, "held slot"),
        (i.update_recipes, "recipes"),
        (i.entity_event, "level"),
        (i.commands, "commands"),
        (i.recipe_book_settings, "book settings"),
        (i.recipe_book_add, "book"),
        (i.player_position, "position"),
        (i.server_data, "server data"),
        (i.player_info_update, "players"),
        (i.initialize_border, "border"),
        (i.set_time, "time"),
        (i.spawn_position, "spawn"),
        (i.game_event, "game event"),
        (i.ticking_state, "ticking"),
        (i.ticking_step, "steps"),
        (i.chunk_center, "center"),
        (i.waypoint, "waypoint"),
        (i.post_effects, "screen effects"),
        (i.container_set_content, "inventory"),
        (i.set_entity_data, "entity data"),
    ];
    packets.iter().filter_map(|p| names.iter().find(|(id, _)| *id == id_of(p)).map(|(_, name)| *name)).collect()
}

/// A guest's first packets are the game's, in its order: the tags it read during the configuration
/// are not sent again, the players already there come before itself, and everything that describes
/// the world after the player list. Fails on the code before (tags again, recipes and players last).
#[test]
fn a_guest_arrives_with_the_packets_of_the_game_in_its_order() {
    let mut t = open("cp06-arrival");
    publish(&mut t, false);
    // A player who has not lived a tick has no waypoint yet.
    server_tick(&mut t);
    let g = join(&mut t, "Guest", 2);
    let packets = guest_packets(&g);
    let expected = [
        "login",
        "difficulty",
        "abilities",
        "held slot",
        "recipes",
        "level",
        "commands",
        "book settings",
        "book",
        "position",
        "server data",
        "players",
        "players",
        "border",
        "time",
        "spawn",
        "game event",
        "ticking",
        "steps",
        "center",
        "waypoint",
        "screen effects",
        "inventory",
    ];
    assert_eq!(arrival(&t, &packets), expected);

    // Every action of the player list at once, the host first.
    let host = super::tests_g3f05::HOST_NAME;
    let told = |names: &[&str]| (0xff, names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
    assert_eq!(player_lists(&t, &packets), [told(&[host]), told(&["Guest"])]);
    let second = join(&mut t, "Second", 2);
    assert_eq!(player_lists(&t, &guest_packets(&second)), [told(&[host, "Guest"]), told(&["Second"])]);
}

/// The player lists among `packets`: the actions, the names.
fn player_lists(t: &T, packets: &[Vec<u8>]) -> Vec<(u8, Vec<String>)> {
    let players = ids(t).player_info_update;
    let read = |p: &Vec<u8>| {
        let list = rc_packets::players::read_info_update(&mut Reader::new(body(p))).expect("player list read back");
        (list.actions, list.entries.into_iter().filter_map(|e| Some(e.profile?.0)).collect())
    };
    packets.iter().filter(|p| id_of(p) == players).map(read).collect()
}

/// The world is described to the guest who arrives, not again to those who are there: they are only
/// told who comes. Fails on the code before (border, clocks, spawn point, tick rate to everyone).
#[test]
fn an_arrival_describes_the_world_to_nobody_else() {
    let mut t = open("cp06-arrival-others");
    publish(&mut t, false);
    let first = join(&mut t, "First", 2);
    let _ = (guest_packets(&first), drain(&t));
    let _second = join(&mut t, "Second", 2);
    assert_eq!(arrival(&t, &guest_packets(&first)), ["players"]);
    let host = drain(&t);
    let world = |e: &Event| {
        matches!(
            e,
            Event::Border(_)
                | Event::Time { .. }
                | Event::SpawnPosition { .. }
                | Event::Difficulty { .. }
                | Event::GameEvent { .. }
                | Event::TickingState { .. }
                | Event::TickingStep(_)
        )
    };
    assert!(!host.iter().any(world), "{host:?}");
    assert_eq!(host.iter().filter(|e| matches!(e, Event::PlayerInfo(_))).count(), 1, "{host:?}");
}

/// Nothing more is told of a guest at rest than the game does: its attributes looked at by the first
/// tick once, its reaches at the end of the world's tick, its speed after its own, and no absorption.
/// Fails on the code before (all three after its own tick).
#[test]
fn a_new_player_is_told_its_first_attributes_and_no_absorption() {
    let mut t = open("cp06-attributes");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let first = guest_packets(&g);
    let i = ids(&t);
    assert!(!first.iter().any(|p| id_of(p) == i.update_attributes), "with its first tick only");
    let own = t.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_ref()).expect("the guest").player_id;
    let mut packets = Vec::new();
    let mut told = Vec::new();
    for tick in 1..=4 {
        server_tick(&mut t);
        let of_tick = guest_packets(&g);
        told.extend(attributes(&t, &of_tick, own).into_iter().map(|a| (tick, a)));
        packets.extend(of_tick);
    }
    let id =
        |name: &str| t.s.data.registry("minecraft:attribute").and_then(|r| r.entries.iter().position(|e| e == name));
    let id = |name: &str| id(name).expect("an attribute") as i32;
    let reaches = ["minecraft:block_interaction_range", "minecraft:entity_interaction_range"];
    let expected = [
        (1, reaches.map(|name| (id(name), 0)).to_vec()),
        (3, vec![(id("minecraft:movement_speed"), 0)]),
    ];
    assert_eq!(told, expected);
    let data = packets.iter().filter(|p| id_of(p) == i.set_entity_data);
    let of_own = data.filter(|p| rc_proto::varint::read_varint(&mut Reader::new(body(p))).ok() == Some(own));
    let of_own: Vec<_> = of_own.map(|p| body(p)[1..].to_vec()).collect();
    let health_and_skin = [9, 3, 0x41, 0xa0, 0, 0, 16, 0, 0x7f, 0xff];
    assert_eq!(of_own, [health_and_skin], "what makes it other than a new entity, then nothing");
}

/// The attributes the packets tell of entity `of`: their number, the count of their modifiers.
fn attributes(t: &T, packets: &[Vec<u8>], of: i32) -> Vec<Vec<(i32, usize)>> {
    let told = packets.iter().filter(|p| id_of(p) == ids(t).update_attributes);
    let read =
        |p: &Vec<u8>| rc_packets::play::read_update_attributes(&mut Reader::new(body(p))).expect("attributes");
    told.map(read)
        .filter(|(entity, _)| *entity == of)
        .map(|(_, all)| all.iter().map(|a| (a.id, a.modifiers.len())).collect())
        .collect()
}

/// A guest is told what its own equipment and its mode change of its attributes, tick by tick, like the
/// host: its armour bar, its reach. Fails on the code before (told on its arrival, then only with an
/// effect or a command).
#[test]
fn a_guest_is_told_its_attributes_as_they_change() {
    let mut t = open("cp06-attribute-changes");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let own = t.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_ref()).expect("the guest").player_id;
    for _ in 0..4 {
        server_tick(&mut t);
    }
    let _ = guest_packets(&g);
    t.s.as_guest(0, |s| (s.loaded, s.teleport) = (true, None));
    let id = |t: &T, name: &str| t.s.data.registry_id("minecraft:attribute", name).expect("an attribute") as i32;
    let worn = crate::player::Stack { id: "minecraft:diamond_chestplate".into(), count: 1, components: None };
    t.s.as_guest(0, |s| s.slots[6] = Some(worn));
    // Changed by its own tick, told by the next tracking pass, one tick in two.
    for _ in 0..3 {
        server_tick(&mut t);
    }
    let (armor, toughness) = (id(&t, "minecraft:armor"), id(&t, "minecraft:armor_toughness"));
    let mut worn = vec![(armor, 1), (toughness, 1)];
    worn.sort_unstable();
    assert_eq!(attributes(&t, &guest_packets(&g), own), [worn.clone()]);
    t.s.as_guest(0, |s| s.slots[6] = None);
    for _ in 0..3 {
        server_tick(&mut t);
    }
    worn.iter_mut().for_each(|a| a.1 = 0);
    assert_eq!(attributes(&t, &guest_packets(&g), own), [worn]);
}

/// The game time told every second is the one before the tick. Fails on the code before (one more).
#[test]
fn the_time_told_is_the_one_before_the_tick() {
    let mut t = open("cp06-time");
    let _ = drain(&t);
    let mut told = Vec::new();
    for _ in 0..40 {
        let (tick, before) = (t.s.tick, t.s.time);
        server_tick(&mut t);
        let times = drain(&t).into_iter().filter_map(|e| match e {
            Event::Time { game_time, clocks } if clocks.is_empty() => Some(game_time),
            _ => None,
        });
        let times: Vec<_> = times.collect();
        assert_eq!(times, if tick % 20 == 0 { vec![before] } else { vec![] }, "tick {tick}");
        told.extend(times);
    }
    assert_eq!(told.len(), 2);
}

/// Guests who come for the first time do not all appear on the same block: somewhere within the
/// `respawn_radius` of the spawn point, on the ground. Fails on the code before (all on the point).
#[test]
fn new_guests_appear_around_the_spawn_point() {
    let mut t = open("cp06-spawn");
    crate::nbtio::set(&mut t.s.rules, "minecraft:respawn_radius", rc_proto::nbt::Nbt::Int(3));
    publish(&mut t, false);
    let _all: Vec<G> = ["A", "B", "C", "D", "E", "F", "G"].iter().map(|n| join(&mut t, n, 2)).collect();
    let places: Vec<_> = (0..7).map(|seat| place(&t, seat)).collect();
    let spawn = t.s.level.spawn_pos;
    for p in &places {
        let away = [p[0] - f64::from(spawn[0]) - 0.5, p[2] - f64::from(spawn[2]) - 0.5];
        assert!(away.iter().all(|d| d.abs() <= 3.0 && d.fract() == 0.0), "{places:?}");
        assert_eq!(p[1], f64::from(FLOOR + 1), "{places:?}");
    }
    assert!(places.iter().any(|p| *p != places[0]), "{places:?}");
}

/// The heightmaps of a chunk packet follow the order of their numbers. Fails on the code before (that
/// of the file, or of their making).
#[test]
fn the_heightmaps_of_a_chunk_are_in_the_order_of_the_game() {
    let t = open("cp06-heightmaps");
    let c = t.s.chunks.get(&(0, 0)).and_then(|c| c.as_ref()).expect("chunk");
    let kinds: Vec<_> = t.s.chunk_packet(c).heightmaps.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [1, 4, 5]);
}

// ---- moves ----

const ID: i32 = 7;

fn at(x: f64) -> PlayerPlace {
    PlayerPlace {
        pos: [x, 64.0, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
        vel: [0.0; 3],
        gliding: false,
        passenger: false,
        needs_sync: false,
        bounced: false,
        replayed: [0.0; 3],
    }
}

/// What the tracker tells of the moves at each of `places`, one tick each.
fn told(tracker: &mut PlayerTracker, places: &[PlayerPlace]) -> Vec<String> {
    let units = |d: &Delta| match d {
        Delta::Linear(d) => format!("straight {d:?}"),
        Delta::Step(ticks, d, _) => format!("{ticks} ticks {d:?}"),
        Delta::Steps(steps, _) => format!("steps {steps:?}"),
    };
    let each = |e: EntityEvent| match e {
        EntityEvent::Move(m) => {
            assert_eq!(m.id, ID);
            format!("move {} {:?}", m.delta.as_ref().map(units).unwrap_or_default(), m.rot)
        }
        EntityEvent::Sync(s) => {
            let ticks: Vec<_> = s.path.steps.iter().map(|s| s.1).collect();
            format!("sync {:?} {ticks:?} head {}", s.path.end(), s.head_yaw)
        }
        EntityEvent::Head { yaw, .. } => format!("head {yaw}"),
        EntityEvent::Motion { velocity, .. } => format!("motion {velocity:?}"),
        e => format!("{e:?}"),
    };
    let tick = |p: &PlayerPlace| {
        let moves = tracker.tick(ID, p, false).unwrap_or_default();
        moves.steps.into_iter().chain([moves.head]).flatten().map(each).collect::<Vec<_>>().join(", ")
    };
    places.iter().map(tick).collect()
}

/// A player who walks is told to the others one tick in two, by the way made since and the ticks it
/// took; at rest, every 60 ticks. Fails on the code before (its whole place every tick, nothing at rest).
#[test]
fn a_walk_is_told_one_tick_in_two() {
    let mut tracker = PlayerTracker::new(&at(0.0), "minecraft:overworld");
    let walk: Vec<_> = (1..=5).map(|i| at(f64::from(i) * 0.125)).collect();
    assert_eq!(
        told(&mut tracker, &walk),
        ["move straight [512, 0, 0] None", "", "move 2 ticks [1024, 0, 0] None", "", "move 2 ticks [1024, 0, 0] None"]
    );
    let still = told(&mut tracker, &[at(0.625); 120]);
    let when: Vec<_> =
        still.iter().enumerate().filter(|(_, e)| !e.is_empty()).map(|(i, e)| (i + 5, e.as_str())).collect();
    assert_eq!(when, [(60, "move 2 ticks [0, 0, 0] None"), (120, "move 2 ticks [0, 0, 0] None")]);
}

/// A turn goes with the step, the head with the next one; a jump, a landing, a long way or the end of a ride tell
/// the whole place, head included; carried, only the way it faces; gliding, its velocity too.
#[test]
fn the_other_moves_of_a_player() {
    let turned = PlayerPlace { yaw: 90.0, ..at(0.0) };
    let mut tracker = PlayerTracker::new(&at(0.0), "minecraft:overworld");
    let _ = told(&mut tracker, &[at(0.0); 2]);
    assert_eq!(told(&mut tracker, &[turned; 2]), ["move  Some((90.0, 0.0))", ""]);
    let jump = PlayerPlace { on_ground: false, ..turned };
    assert_eq!(told(&mut tracker, &[jump; 2]), ["sync [0.0, 64.0, 0.5] [2] head 90", ""]);
    let far = PlayerPlace { pos: [9.0, 64.0, 0.5], ..jump };
    assert_eq!(told(&mut tracker, &[far; 2]), ["sync [9.0, 64.0, 0.5] [2] head 90", ""]);
    let ride = PlayerPlace { pos: [9.5, 64.0, 0.5], passenger: true, ..far };
    assert_eq!(told(&mut tracker, &[ride; 2]), ["", ""]);
    let down = PlayerPlace { passenger: false, ..ride };
    assert_eq!(told(&mut tracker, &[down; 2]), ["sync [9.5, 64.0, 0.5] [2] head 90", ""]);
    // Its data changed between two looks: the next step lasts one tick.
    let near = PlayerPlace { pos: [9.75, 64.0, 0.5], ..down };
    assert!(tracker.tick(ID, &down, false).is_some_and(|m| m.steps.iter().all(Option::is_none)));
    assert!(tracker.tick(ID, &down, true).is_some());
    assert_eq!(told(&mut tracker, &[near; 2]), ["move 1 ticks [1024, 0, 0] None", ""]);
    let glide = PlayerPlace { vel: [0.0, 0.0, 1.0], gliding: true, ..near };
    assert_eq!(told(&mut tracker, &[glide; 2]), ["motion [0.0, 0.0, 1.0]", ""]);
}

/// Both sides of an open world: the guest hears of the host's walk one tick in two, and an observer
/// paired late starts from the place the moves are counted from.
#[test]
fn a_guest_follows_the_walk_of_the_host() {
    let mut t = open("cp06-walk");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let i = ids(&t);
    let mut held = None;
    let mut moves = 0;
    for tick in 0..12 {
        t.s.pos[0] += 0.125;
        t.s.lan_tick();
        for p in guest_packets(&g) {
            let r = &mut Reader::new(body(&p));
            if id_of(&p) == i.add_entity {
                let add = rc_packets::entity::read_add_entity(r).expect("add read back");
                held = (add.id == t.s.player_id).then_some(add.pos).or(held);
            } else if id_of(&p) == i.move_entity_pos {
                let step = rc_packets::entity::read_move_pos(r, false).expect("move read back");
                assert_eq!(step.id, t.s.player_id);
                let path = step.delta.expect("a step").path(held.expect("the host known first"));
                held = Some(path.end());
                moves += 1;
                assert_eq!(held, Some(t.s.pos), "tick {tick}");
            }
        }
    }
    assert!((5..=6).contains(&moves), "one tick in two: {moves}");
}

/// A falling pig: every step told after the first says how many ticks it lasts, and together they last as
/// long as the fall was looked at. A shulker, taken elsewhere every fourth tick, is told straight away. Fails
/// on the code before (no step ever, which the clients spread over the interval of the species).
#[test]
fn the_steps_of_the_mobs_say_how_long_they_last() {
    let mut t = open("cp06-mob-steps");
    let [x, y, z] = t.s.pos;
    for kind in ["pig", "shulker"] {
        let src = t.s.server_source();
        assert!(t.s.perform(src, &format!("summon minecraft:{kind} {} {} {z}", x + 2.0, y + 12.0)).0);
    }
    let mut moves: Vec<(i32, Delta)> = Vec::new();
    let mut kinds: Vec<(i32, i32)> = Vec::new();
    let _ = drain(&t);
    for tick in 0..13 {
        if tick % 4 == 3 {
            let shulker = t.s.mobs.list.iter_mut().find(|m| m.kind == crate::mobs::species::Kind::Shulker);
            shulker.expect("the shulker").add_pos([1.0, 0.0, 0.0]);
        }
        server_tick(&mut t);
        for e in drain(&t) {
            match e {
                Event::Entity(EntityEvent::Add(a)) => kinds.push((a.id, a.kind)),
                Event::Entity(EntityEvent::Move(m)) => moves.extend(m.delta.map(|d| (m.id, d))),
                _ => {}
            }
        }
    }
    let of = |name: &str| {
        let kind = t.s.entity_kind_id(name);
        let id = kinds.iter().find(|k| k.1 == kind).expect("announced").0;
        moves.iter().filter(|m| m.0 == id).map(|m| m.1.clone()).collect::<Vec<_>>()
    };
    let pig = of("minecraft:pig");
    assert!(pig.len() >= 3, "{pig:?}");
    let ticks: Vec<_> = pig.iter().map(|d| if let Delta::Step(ticks, ..) = d { *ticks } else { 0 }).collect();
    assert_eq!(ticks[1..], vec![3; ticks.len() - 1], "{pig:?}");
    let shulker = of("minecraft:shulker");
    assert!(shulker.iter().filter(|d| **d == Delta::Linear([4096, 0, 0])).count() >= 2, "{shulker:?}");
    assert!(shulker.iter().all(|d| matches!(d, Delta::Linear(_))), "{shulker:?}");
}

// ---- bounces ----

/// A bounce ends a step in the tick it is seen, told with the next look, on either parity of the tracker. What
/// the packets of the player had the server replay since moves the steps already made: that of a player who
/// goes up again ends where the player is now, as the game does. Carried, no step is kept. Fails on the code
/// before (one step, whatever happened on the way).
#[test]
fn a_bounce_ends_a_step_of_a_player() {
    let mut tracker = PlayerTracker::new(&at(0.0), "minecraft:overworld");
    let bounced = |x: f64| PlayerPlace { bounced: true, ..at(x) };
    let _ = told(&mut tracker, &[at(0.0)]);
    // Seen between two looks, then nothing replayed (a body pushed about by the server alone).
    assert_eq!(
        told(&mut tracker, &[bounced(0.125), at(0.375)]),
        ["", "move steps [(1, [512, 0, 0]), (1, [1024, 0, 0])] None"]
    );
    // Replayed: both steps end at the same place.
    let replayed = PlayerPlace { replayed: [0.25, 0.0, 0.0], ..at(0.75) };
    assert_eq!(
        told(&mut tracker, &[bounced(0.5), replayed]),
        ["", "move steps [(1, [1536, 0, 0]), (1, [0, 0, 0])] None"]
    );
    // Seen by the look itself: one step, the ticks of the way.
    assert_eq!(told(&mut tracker, &[at(0.875), bounced(1.0)]), ["", "move steps [(2, [1024, 0, 0])] None"]);
    // The whole place: the same steps.
    let up = PlayerPlace { on_ground: false, ..at(1.25) };
    assert_eq!(told(&mut tracker, &[bounced(1.125), up]), ["", "sync [1.25, 64.0, 0.5] [1, 1] head 0"]);
    // Carried: what was kept is forgotten.
    let ride = PlayerPlace { passenger: true, ..up };
    let _ = told(&mut tracker, &[PlayerPlace { bounced: true, ..up }, ride, ride]);
    assert_eq!(told(&mut tracker, &[up]), ["sync [1.25, 64.0, 0.5] [2] head 0"]);
}

/// Slime all over the floor.
fn on_slime(t: &mut T) {
    let slime = t.s.default_state("minecraft:slime_block");
    for x in -6..=6 {
        for z in -6..=6 {
            t.s.set_block([x, FLOOR, z], slime, 2);
        }
    }
}

/// A guest bounces on slime, nine ticks a turn, its client saying that it lands at the last one only, then rests
/// there. The body its server simulates bounces where the client's comes down: each rise is then a jump, told in
/// its own tick on either parity, and the step due is heard as the body touches the slime. At rest, the body goes
/// on bouncing: a step ends there, and ends where the guest has walked since when it is told. The game's packets (`tools/compare`,
/// scene `network/bounces`). Fails on the code before (no jump, no step, no sound).
#[test]
fn a_guest_who_bounces_on_slime_is_told_as_the_game_does() {
    let (mut t, _g) = beside_the_host("cp06-guest-slime");
    on_slime(&mut t);
    let id = guest_id(&t);
    let step = sound_id(&t, "minecraft:block.slime_block.step");
    t.s.as_guest(0, |s| moves(s, 0.0, true));
    server_tick(&mut t);
    let _ = drain(&t);
    let (mut looks, mut heard, mut walked) = (Vec::new(), Vec::new(), 0.0);
    for tick in 0..38 {
        t.s.as_guest(0, |s| {
            s.handle(crate::input::Input::TickEnd);
            (s.mobs.rec.player_move_dist, s.mobs.rec.player_next_step) = (if tick == 8 { 1.5 } else { 0.0 }, 0.0);
            let turn = tick % 9;
            let up = if turn < 3 { 0.375 * f64::from(turn + 1) } else { 0.1875 * f64::from(8 - turn) };
            if tick < 36 {
                moves(s, up, tick == 35);
            } else if tick == 37 {
                s.pos[0] += 0.25;
                let to = s.pos;
                s.pos[0] -= 0.25;
                let step = crate::input::Input::Move { pos: Some(to), rot: None, on_ground: true, horizontal_collision: false };
                s.handle(step);
            }
        });
        server_tick(&mut t);
        for e in drain(&t) {
            let steps: Vec<i32> = match e {
                Event::Entity(EntityEvent::Move(Move { id: of, delta: Some(d), .. })) if of == id => {
                    let way = d.path([0.0; 3]);
                    // What its packets did since a step moves that step too.
                    assert!(way.steps.iter().all(|step| step.0 == way.end()), "tick {tick}: {way:?}");
                    walked = way.end()[0];
                    way.steps.iter().map(|s| s.1).collect()
                }
                Event::Entity(EntityEvent::Sync(s)) if s.id == id => {
                    assert!(s.path.steps.iter().all(|step| step.0 == s.path.end()), "{s:?}");
                    s.path.steps.iter().map(|s| s.1).collect()
                }
                e => {
                    heard.extend(sound_ids(&[e]).iter().filter(|id| **id == step).map(|_| tick));
                    continue;
                }
            };
            looks.push((tick, steps));
        }
    }
    let when = |ticks: &[i32]| looks.iter().filter(|(tick, _)| ticks.contains(tick)).cloned().collect::<Vec<_>>();
    assert_eq!(when(&[9, 18, 27]), [(9, vec![2]), (18, vec![1]), (27, vec![2])], "{looks:?}");
    assert_eq!(when(&[35, 36, 37]), [(35, vec![2]), (37, vec![1, 1])], "{looks:?}");
    assert_eq!(walked, 0.25, "the last look");
    assert_eq!(heard, [8], "the step due, as the body touches the slime");
}

/// The ways told of entity `id` in `ticks` ticks, from `base`: the tick and the steps.
fn ways(t: &mut T, id: i32, mut base: [f64; 3], ticks: usize) -> Vec<(usize, rc_packets::entity::PositionPath)> {
    let mut ways = Vec::new();
    for tick in 0..ticks {
        server_tick(t);
        for e in drain(t) {
            let way = match e {
                Event::Entity(EntityEvent::Move(m)) if m.id == id => m.delta.map(|d| d.path(base)),
                Event::Entity(EntityEvent::Sync(s)) if s.id == id => Some(s.path),
                _ => None,
            };
            if let Some(way) = way {
                base = way.end();
                ways.push((tick, way));
            }
        }
    }
    ways
}

/// `summon`s an entity 2.5 blocks above the slime, two blocks from the host: its number and its place.
fn above_the_slime(t: &mut T, summon: &str) -> (i32, [f64; 3]) {
    let _ = drain(t);
    let at = [2.5, f64::from(FLOOR + 1) + 2.5, 0.5];
    let (kind, tag) = summon.split_once(' ').unwrap_or((summon, ""));
    let src = t.s.server_source();
    assert!(t.s.perform(src, format!("summon minecraft:{kind} {} {} {} {tag}", at[0], at[1], at[2]).trim_end()).0);
    let kind = t.s.entity_kind_id(&format!("minecraft:{kind}"));
    for _ in 0..3 {
        let new = drain(t).into_iter().find_map(|e| match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == kind => Some((a.id, a.pos)),
            _ => None,
        });
        if let Some(new) = new {
            return new;
        }
        server_tick(t);
    }
    panic!("{summon}: not announced");
}

/// A living being the server alone moves bounces on slime between two looks: the others are told the bottom of
/// the bounce, on the slime, then the rise. Fails on the code before (straight from the fall to the rise).
#[test]
fn a_bounce_of_a_living_being_is_told_with_its_bottom() {
    let mut t = open("cp06-living-slime");
    on_slime(&mut t);
    let floor = f64::from(FLOOR + 1);
    for kind in ["pig", "armor_stand", "mannequin"] {
        let (id, base) = above_the_slime(&mut t, kind);
        let ways = ways(&mut t, id, base, 90);
        let in_steps: Vec<_> = ways.iter().filter(|(_, w)| w.steps.len() > 1).collect();
        assert!(!in_steps.is_empty(), "{kind}: {ways:?}");
        for (_, way) in in_steps {
            let [(bottom, before), (top, after)] = way.steps[..] else { panic!("{kind}: {way:?}") };
            assert!((bottom[1] - floor).abs() < 0.001 && top[1] > floor + 0.1, "{kind}: {way:?}");
            assert!(before >= 1 && after >= 1 && before + after <= 3, "{kind}: {way:?}");
        }
        assert!(t.s.perform(t.s.server_source(), "kill @e[type=!player]").0);
    }
}

/// What the clients move by themselves, a lid or a piston, moves the steps kept of a mob too: they all end where
/// it is now. Fails when the push is not reported to its tracker (the first step ends where it was).
#[test]
fn a_push_the_clients_make_too_moves_the_steps_kept() {
    let mut t = open("cp06-pushed-steps");
    let around: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
    t.s.load_now(&around);
    let y = FLOOR + 1;
    for by_piston in [false, true] {
        assert!(t.s.perform(t.s.server_source(), &format!("summon minecraft:pig 3.4 {y} 3.5 {{NoAI:true}}")).0);
        let id = t.s.mobs.list.iter().last().expect("the pig").id;
        let mut base = t.s.mobs.get(id).expect("the pig").pos();
        let _ = drain(&t);
        let mut kept = 0;
        for tick in 0..12 {
            if by_piston && tick == 4 {
                for put in ["2 Y 3 minecraft:piston[facing=east]", "1 Y 3 minecraft:redstone_block"] {
                    let put = put.replace('Y', &y.to_string());
                    assert!(t.s.perform(t.s.server_source(), &format!("setblock {put}")).0);
                }
            } else if !by_piston && tick >= 5 {
                let area = t.s.mobs.get(id).expect("the pig").bbox();
                t.s.shulker_shove(None, &area, [0.1, 0.0, 0.0]);
            }
            // Every tick ends a step.
            t.s.mobs.get_mut(id).expect("the pig").track.bounced = true;
            for (_, way) in ways(&mut t, id, base, 1) {
                let end = way.end();
                if way.steps.len() > 1 && end[0] - base[0] > 0.05 {
                    kept += 1;
                    let together = way.steps.iter().all(|(at, _)| (at[0] - end[0]).abs() < 0.001);
                    assert!(together, "by a piston: {by_piston}, tick {tick}: {way:?}");
                }
                base = end;
            }
        }
        assert!(kept > 0, "by a piston: {by_piston}: no step kept across a push");
        assert!(t.s.perform(t.s.server_source(), "kill @e[type=!player]").0);
        // Dying, it would still push the next one.
        for _ in 0..25 {
            server_tick(&mut t);
        }
    }
}

/// What is not alive is told straight away, in the very tick it bounced instead of its next interval: the
/// ticks of the game's packets, for the same falls; the minecart's by its rule. Fails on the code before (steps for the TNT, the bounces
/// told up to twenty ticks late).
#[test]
fn a_bounce_of_a_thing_is_told_at_once() {
    let mut t = open("cp06-things-slime");
    on_slime(&mut t);
    let floor = f64::from(FLOOR + 1);
    let still = "Motion:[0.0d,0.0d,0.0d]";
    // The orbs do not come to it.
    t.s.game_mode = 3;
    for (thing, first_bounce) in [
        (format!("item {{{still},PickupDelay:32767,Item:{{id:\"minecraft:stone\",count:1}}}}"), 11),
        (format!("experience_orb {{{still},Value:1}}"), 12),
        (format!("tnt {{{still},fuse:200}}"), 11),
        (format!("minecart {{{still}}}"), 11),
    ] {
        let (id, base) = above_the_slime(&mut t, &thing);
        let ways = ways(&mut t, id, base, 40);
        assert!(ways.iter().all(|(_, w)| w.linear), "{thing}: {ways:?}");
        let landed = ways.iter().find(|(_, w)| (w.end()[1] - floor).abs() < 0.001).map(|(tick, _)| *tick);
        assert_eq!(landed, Some(first_bounce), "{thing}: {ways:?}");
        if thing.starts_with("minecart") {
            // Its second bounce is not on the beat of three ticks, which starts again there.
            let looks: Vec<_> = ways.iter().map(|(tick, _)| *tick).collect();
            assert_eq!(looks[..9], [0, 3, 6, 9, 11, 14, 17, 19, 22], "{ways:?}");
        }
        assert!(t.s.perform(t.s.server_source(), "kill @e[type=!player]").0);
    }
}

// ---- when it is told ----

/// An open world with a guest in game, ready to play, two blocks from the host, both told of each other.
fn beside_the_host(tag: &str) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    t.s.as_guest(0, |s| (s.loaded, s.teleport) = (true, None));
    // The host moves: they see each other.
    for _ in 0..4 {
        t.s.note_movement();
        server_tick(&mut t);
    }
    let _ = (guest_packets(&g), drain(&t));
    (t, g)
}

fn guest_id(t: &T) -> i32 {
    t.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_ref()).expect("the guest").player_id
}

/// The values of entity `of` the host is told in the next tick, and how many packets of them the guest gets.
fn data_of_next_tick(t: &mut T, g: &G, of: i32) -> (Vec<(u8, Meta)>, usize) {
    server_tick(t);
    let values = drain(t).into_iter().filter_map(|e| match e {
        Event::Entity(EntityEvent::Data { id, values }) if id == of => Some(values),
        _ => None,
    });
    let entity_data = ids(t).set_entity_data;
    let of_it = |p: &Vec<u8>| {
        id_of(p) == entity_data && rc_proto::varint::read_varint(&mut Reader::new(body(p))).ok() == Some(of)
    };
    (values.flatten().collect(), guest_packets(g).iter().filter(|p| of_it(p)).count())
}

/// Shift goes with the tracking of the very tick it is received in, the pose it gives with the next
/// one's; the player who crouches is told both, like those who see it. Fails on the code before (both
/// in one packet, at the end of the tick, and nothing to the player itself).
#[test]
fn a_crouch_is_told_in_two_ticks_to_everyone() {
    let (mut t, g) = beside_the_host("cp06-crouch");
    let id = guest_id(&t);
    t.s.as_guest(0, |s| s.sneaking = true);
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![(0, Meta::Byte(2))], 1));
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![(6, Meta::Pose(5))], 1));
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![], 0));
}

/// The packet by which a client starts or ends its sprint, handled for the installed player.
fn sprint(s: &mut crate::server::Server, start: bool) {
    let mut packet = Vec::new();
    for v in [s.peer.ids().player_command, s.player_id, if start { 1 } else { 2 }, 0] {
        rc_proto::varint::write_varint(&mut packet, v);
    }
    s.dispatch_packet(&packet);
}

/// What the host and the guest are told of entity `of` in the next tick: its shared flags, then its
/// movement speed's modifiers.
fn sprint_of_next_tick(t: &mut T, g: &G, of: i32) -> [(Option<i8>, Option<usize>); 2] {
    server_tick(t);
    let speed = t.s.data.registry_id("minecraft:attribute", "minecraft:movement_speed").expect("speed") as i32;
    let flags_in = |values: &[(u8, Meta)]| match values.first() {
        Some((0, Meta::Byte(b))) => Some(*b),
        _ => None,
    };
    let (mut host, mut guest) = ((None, None), (None, None));
    for e in drain(t) {
        match e {
            Event::Entity(EntityEvent::Data { id, values }) if id == of => host.0 = host.0.or_else(|| flags_in(&values)),
            Event::Attributes { entity, attributes } if entity == of => {
                host.1 = attributes.iter().find(|a| a.id == speed).map(|a| a.modifiers.len());
            }
            _ => {}
        }
    }
    let packets = guest_packets(g);
    for p in packets.iter().filter(|p| id_of(p) == ids(t).set_entity_data) {
        let r = &mut Reader::new(body(p));
        // Entity, then index 0 of type 0 (a byte), its value.
        if rc_proto::varint::read_varint(r).ok() == Some(of)
            && let [0, 0, flags, ..] = body(p)[body(p).len() - r.remaining()..]
        {
            guest.0 = Some(flags as i8);
        }
    }
    let told = attributes(t, &packets, of);
    guest.1 = told.iter().flatten().find(|a| a.0 == speed).map(|a| a.1);
    [host, guest]
}

/// A sprint is its flag and its speed, both told in the tick its packet comes in, whichever tick of the
/// tracking it is: to the guest who runs, to those who see it, the host's to the guest. Fails on the code
/// before (the speed one or two ticks after the flag).
#[test]
fn a_sprint_is_told_with_its_speed() {
    let (mut t, g) = beside_the_host("cp06-sprint");
    let (guest, host) = (guest_id(&t), t.s.player_id);
    // Then with the other parity.
    for rest in [2, 3] {
        t.s.as_guest(0, |s| sprint(s, true));
        assert_eq!(sprint_of_next_tick(&mut t, &g, guest), [(Some(8), Some(1)); 2]);
        assert_eq!(sprint_of_next_tick(&mut t, &g, guest), [(None, None); 2]);
        t.s.as_guest(0, |s| sprint(s, false));
        assert_eq!(sprint_of_next_tick(&mut t, &g, guest), [(Some(0), Some(0)); 2]);
        sprint(&mut t.s, true);
        assert_eq!(sprint_of_next_tick(&mut t, &g, host)[1], (Some(8), Some(1)));
        sprint(&mut t.s, false);
        assert_eq!(sprint_of_next_tick(&mut t, &g, host)[1], (Some(0), Some(0)));
        for _ in 0..rest {
            server_tick(&mut t);
        }
        let _ = (guest_packets(&g), drain(&t));
    }
    // An effect likewise, with what else the player does.
    t.s.as_guest(0, |s| {
        s.sneaking = true;
        s.add_effect(crate::effects::Inst::new("minecraft:speed", 600, 0));
    });
    assert_eq!(sprint_of_next_tick(&mut t, &g, guest), [(Some(2), Some(1)); 2]);
}

/// The longer reaches of the creative mode come with the player's world part, before the changes of the
/// tick are told; that a spectator cannot be seen, at once. Fails on the code before (the reaches a
/// tick later).
#[test]
fn a_new_mode_hides_at_once_and_reaches_with_the_tick() {
    let (mut t, g) = beside_the_host("cp06-mode");
    let id = guest_id(&t);
    let reaches = ["minecraft:block_interaction_range", "minecraft:entity_interaction_range"]
        .map(|name| (t.s.data.registry_id("minecraft:attribute", name).expect("a reach") as i32, 1));
    // The flags changed as well: the attributes would go in this tick.
    t.s.as_guest(0, |s| (s.set_game_mode(1), s.sneaking = true));
    server_tick(&mut t);
    assert_eq!(attributes(&t, &guest_packets(&g), id), [reaches.to_vec()]);
    t.s.as_guest(0, |s| s.sneaking = false);
    server_tick(&mut t);
    assert_eq!(attributes(&t, &guest_packets(&g), id), [] as [Vec<_>; 0]);
    for _ in 0..3 {
        server_tick(&mut t);
    }
    let _ = (guest_packets(&g), drain(&t));

    t.s.as_guest(0, |s| s.set_game_mode(3));
    let flags = sprint_of_next_tick(&mut t, &g, id)[1].0;
    assert_eq!(flags, Some(0x20));
    t.s.as_guest(0, |s| s.set_game_mode(0));
    let flags = sprint_of_next_tick(&mut t, &g, id)[1].0;
    assert_eq!(flags, Some(0));
}

/// Two players in each other's way move apart, half a block between them: 0.05 × √0.5 each. Not a
/// spectator, nor one asleep. Fails on the code before (nothing between two players).
#[test]
fn two_players_push_each_other() {
    let (mut t, _g) = beside_the_host("cp06-push");
    let at = t.s.pos;
    let pushed = |t: &mut T, prepare: fn(&mut crate::server::Server)| {
        t.s.as_guest(0, |s| {
            (s.pos, s.mobs.player_vel, s.game_mode, s.life.vit.sleeping) = ([at[0] + 0.5, at[1], at[2]], [0.0; 3], 0, None);
            prepare(s);
        });
        t.s.mobs.player_vel = [0.0; 3];
        t.s.player_pushes_mobs();
        [t.s.mobs.player_vel[0], t.s.as_guest(0, |s| s.mobs.player_vel[0])]
    };
    let push = 0.5f64.sqrt() * f64::from(0.05f32);
    let found = pushed(&mut t, |_| {});
    assert!((found[0] + push).abs() < 1e-12 && (found[1] - push).abs() < 1e-12, "{found:?}");
    assert_eq!(pushed(&mut t, |s| s.game_mode = 3), [0.0; 2], "spectator");
    assert_eq!(pushed(&mut t, |s| s.life.vit.sleeping = Some([0, 0, 0])), [0.0; 2], "asleep");
    assert_eq!(pushed(&mut t, |s| s.pos[0] += 1.0), [0.0; 2], "out of reach");
}

/// A flight refused to a guest: the flags its client got wrong come back in the very tick, once. Fails on
/// the code before (a tick later).
#[test]
fn a_refused_flight_is_told_at_once() {
    let (mut t, g) = beside_the_host("cp06-refused-flight");
    let id = guest_id(&t);
    t.s.as_guest(0, |s| s.start_fall_flying());
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![(0, Meta::Byte(0))], 1));
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![], 0));
}

/// Hurt, a guest is told its health, then the velocity of the blow, in one tick. Fails on the code before
/// (the velocity first). What changes between two ticks without a blow goes with the next tracking too.
#[test]
fn a_blow_is_told_health_first_then_velocity() {
    let (mut t, g) = beside_the_host("cp06-blow");
    let id = guest_id(&t);
    t.s.as_guest(0, |s| assert!(s.hurt("minecraft:generic", 3.0)));
    let _ = guest_packets(&g);
    server_tick(&mut t);
    let i = ids(&t);
    let order: Vec<_> = guest_packets(&g)
        .iter()
        .map(|p| id_of(p))
        .filter(|&p| p == i.set_entity_data || p == i.set_entity_motion)
        .collect();
    assert_eq!(order, [i.set_entity_data, i.set_entity_motion]);

    for _ in 0..2 {
        server_tick(&mut t);
    }
    let _ = (guest_packets(&g), drain(&t));
    t.s.as_guest(0, |s| {
        s.add_effect(crate::effects::Inst::new("minecraft:absorption", 600, 0));
        s.heal(1.0);
    });
    let (values, _) = data_of_next_tick(&mut t, &g, id);
    assert!(matches!(values[..], [(9, Meta::Float(18.0)), (10, _), (17, Meta::Float(4.0))]), "{values:?}");
}

/// The particles of an effect, and whether it hides, go with the next tracking, in one packet with what
/// else the effect changes. Fails on the code before (after the player's own tick, so a tick later).
#[test]
fn the_look_of_an_effect_is_told_at_once() {
    let (mut t, g) = beside_the_host("cp06-effect-look");
    let id = guest_id(&t);
    t.s.as_guest(0, |s| {
        for name in ["minecraft:absorption", "minecraft:invisibility", "minecraft:glowing"] {
            s.add_effect(crate::effects::Inst::new(name, 600, 0));
        }
    });
    let (values, packets) = data_of_next_tick(&mut t, &g, id);
    assert!(matches!(&values[..], [(0, Meta::Byte(0x60)), (10, Meta::Particles(p)), (17, Meta::Float(4.0))] if p.len() == 3), "{values:?}");
    assert_eq!(packets, 1);
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![], 0));
}

/// A guest standing on the ground turns spectator: it no longer stands there, which the others are told
/// although it has not moved; back in survival mode, its weight puts it there again, its client silent.
/// Fails on the code before (nothing told).
#[test]
fn a_spectator_is_not_on_the_ground() {
    let (mut t, _g) = beside_the_host("cp06-spectator-ground");
    let id = guest_id(&t);
    t.s.game_mode = 3; // another spectator goes on seeing it
    for _ in 0..4 {
        server_tick(&mut t);
    }
    let _ = drain(&t);
    for (mode, on_ground) in [(3, false), (0, true)] {
        t.s.as_guest(0, |s| s.set_game_mode(mode));
        let mut told = vec![];
        for _ in 0..4 {
            server_tick(&mut t);
            told.extend(drain(&t).into_iter().filter_map(|e| match e {
                Event::Entity(rc_client::EntityEvent::Sync(p)) if p.id == id => Some(p.on_ground),
                _ => None,
            }));
        }
        assert_eq!(told, [on_ground], "mode {mode}");
    }
}

/// Dead and taken out of the world, a guest is told nothing more of itself until it respawns. Fails on the
/// code before (its flags went on reaching it).
#[test]
fn a_guest_removed_after_its_death_hears_nothing_of_itself() {
    let (mut t, g) = beside_the_host("cp06-removed");
    let id = guest_id(&t);
    t.s.as_guest(0, |s| assert!(s.hurt("minecraft:generic", 100.0)));
    server_tick(&mut t);
    let _ = guest_packets(&g);
    t.s.as_guest(0, |s| s.sneaking = true);
    assert_eq!(data_of_next_tick(&mut t, &g, id).1, 1, "dying, it is still there");
    for _ in 0..25 {
        server_tick(&mut t);
    }
    let _ = (guest_packets(&g), drain(&t));
    t.s.as_guest(0, |s| s.sneaking = false);
    assert_eq!(data_of_next_tick(&mut t, &g, id), (vec![], 0));
}

/// Teleported by a command, a player stands on the ground at once and stays there: its first simulated tick,
/// with no speed at all, says nothing of the ground. Fails without that rule (said in the air for a tick).
#[test]
fn a_teleported_player_stays_on_the_ground() {
    let mut t = open("cp06-teleport-ground");
    t.s.pos = [4.5, f64::from(FLOOR) + 1.0, 4.5];
    t.s.after_command_teleport(crate::commands::ents::E::Player, [false; 3]);
    t.s.player_velocity_tick();
    assert!(t.s.on_ground, "first tick");
    t.s.player_velocity_tick();
    assert!(t.s.on_ground, "then its weight");
}

/// A new mode is told in the order of the game: abilities, list of the players, mode, abilities again. A
/// spectator back in creative mode over the ground no longer flies, higher up it does. Fails on the code
/// before (mode, abilities once, list; always in flight).
#[test]
fn a_new_mode_is_told_in_the_order_of_the_game() {
    let mut t = open("cp06-mode-order");
    let order = |t: &T| {
        let name = |e: Event| match e {
            Event::Abilities(a) => Some(if a.flying { "flies" } else { "walks" }),
            Event::PlayerInfo(_) => Some("list"),
            Event::GameEvent { kind: 3, .. } => Some("mode"),
            _ => None,
        };
        drain(t).into_iter().filter_map(name).collect::<Vec<_>>()
    };
    t.s.set_game_mode(3);
    assert_eq!(order(&t), ["flies", "list", "mode", "flies"]);
    t.s.pos[1] = f64::from(FLOOR) + 1.5;
    t.s.set_game_mode(1);
    assert_eq!(order(&t), ["walks", "list", "mode", "walks"]);
    t.s.set_game_mode(3);
    t.s.pos[1] = f64::from(FLOOR) + 2.5;
    let _ = drain(&t);
    t.s.set_game_mode(1);
    assert_eq!(order(&t), ["flies", "list", "mode", "flies"]);
}

/// What a player holds is told by its own tick, not by the tracking of the next one.
#[test]
fn a_held_item_is_told_in_the_tick_it_changes() {
    let (mut t, _g) = beside_the_host("cp06-held");
    let id = guest_id(&t);
    let sword = crate::player::Stack { id: "minecraft:iron_sword".into(), count: 1, components: None };
    t.s.as_guest(0, |s| s.slots[36 + s.held as usize] = Some(sword));
    let mut told = || {
        server_tick(&mut t);
        let mine = |e: &Event| matches!(e, Event::Entity(EntityEvent::Equipment { id: of, .. }) if *of == id);
        drain(&t).iter().filter(|e| mine(e)).count()
    };
    assert_eq!([told(), told()], [1, 0]);
}

/// The health and the experience of a guest come with its first tick, once its advancements are told.
/// Fails on the code before (as it joined, before them).
#[test]
fn a_new_guest_is_told_its_health_after_its_advancements() {
    let mut t = open("cp06-health");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let i = ids(&t);
    let of_interest = |g: &G| {
        let kept =
            [(i.update_advancements, "advancements"), (i.set_health, "health"), (i.set_experience, "experience")];
        let name = |p: &Vec<u8>| kept.iter().find(|(id, _)| *id == id_of(p)).map(|(_, name)| *name);
        guest_packets(g).iter().filter_map(name).collect::<Vec<_>>()
    };
    assert!(of_interest(&g).is_empty());
    server_tick(&mut t);
    assert_eq!(of_interest(&g), ["advancements", "health", "experience"]);
    server_tick(&mut t);
    assert!(of_interest(&g).is_empty());
}

/// The locator bar of the others shows a newcomer at the end of its first tick, hides who crouches the
/// tick after its pose, and follows a jumper down to where its body falls on the server and back up.
/// Fails on the code before (a tick late, a tick early, no way down).
#[test]
fn the_locator_bar_follows_the_ticks_of_a_player() {
    let mut t = open("cp06-locator");
    publish(&mut t, false);
    // The waypoints between the players' ticks and the next number, as in the turn of the server.
    let turn = |t: &mut T| {
        t.s.game_tick();
        t.s.lan_guests_tick();
        t.s.waypoints_tick();
        t.s.tick += 1;
    };
    turn(&mut t);
    let _g = join(&mut t, "Guest", 2);
    let uuid = t.s.lan.as_ref().expect("open").guests[0].uuid;
    let seen = |t: &T| super::tests_waypoints::about(&super::tests_waypoints::host_waypoints(t), uuid);
    let ops = |list: Vec<(WaypointOp, WaypointPos)>| list.iter().map(|w| w.0).collect::<Vec<_>>();
    assert_eq!(ops(seen(&t)), [], "nothing lived yet");
    turn(&mut t);
    assert_eq!(ops(seen(&t)), [WaypointOp::Track]);

    t.s.as_guest(0, |s| (s.loaded, s.teleport) = (true, None));
    turn(&mut t);
    let _ = seen(&t);
    t.s.as_guest(0, |s| s.sneaking = true);
    turn(&mut t);
    assert_eq!(t.s.as_guest(0, |s| s.player_pose()), crate::mobs::PlayerPose::Crouching);
    assert_eq!(ops(seen(&t)), [], "its pose has just changed");
    turn(&mut t);
    assert_eq!(ops(seen(&t)), [WaypointOp::Untrack]);
    t.s.as_guest(0, |s| s.sneaking = false);
    for _ in 0..2 {
        turn(&mut t);
    }
    let _ = seen(&t);

    let up = FLOOR + 4;
    t.s.as_guest(0, |s| {
        (s.pos[1], s.on_ground) = (f64::from(up), false);
        s.mobs.player_vel = [0.0, -0.5, 0.0];
    });
    turn(&mut t);
    let heights: Vec<_> = seen(&t)
        .iter()
        .map(|w| match w.1 {
            WaypointPos::Block(p) => p[1],
            _ => panic!("{w:?}"),
        })
        .collect();
    assert_eq!(heights, [up, up - 1, up]);
}

/// A guest who goes to another world by a portal shows on the bar of the player there where it arrives,
/// never at its place in the world it left; the same through a passage within a world. Fails on the code
/// before (shown there, then at the old place, then there again).
#[test]
fn a_passage_is_followed_to_its_end_only() {
    use super::tests_guest_worlds as worlds;
    let (mut p, _dir) = crate::other_dimension_send_tests::new_world("cp06-passage");
    let run = |p: &mut _, c: &str| drop(crate::other_dimension_send_tests::run(p, c));
    let (_guest, _keep) = worlds::add_guest(&mut p, [5.0, -60.0, 0.5]);
    run(&mut p, "fill 3 -61 0 6 -57 0 minecraft:obsidian");
    run(&mut p, "fill 4 -60 0 5 -58 0 minecraft:air");
    run(&mut p, "setblock 4 -60 0 minecraft:fire");
    worlds::host_to_nether(&mut p);
    let uuid = p.s.lan.as_ref().expect("open").guests[0].uuid;
    let _ = p.take_events();
    worlds::guest_ctx_mut(&mut p.s).game_mode = 1; // creative: no portal delay
    let seen = |p: &mut crate::blocks::probe::Probe| {
        let list: Vec<_> =
            p.take_events().into_iter().filter_map(|e| if let Event::Waypoint(w) = e { Some(*w) } else { None }).collect();
        super::tests_waypoints::about(&list, uuid)
    };
    let mut told = Vec::new();
    for _ in 0..4 {
        worlds::step(&mut p, 1);
        p.s.tick -= 1;
        p.s.waypoints_tick();
        p.s.tick += 1;
        told.extend(seen(&mut p));
        if !told.is_empty() {
            break;
        }
    }
    let arrival = worlds::guest_ctx_mut(&mut p.s).pos;
    let block = |at: [f64; 3]| WaypointPos::Block(crate::mobs::mth::block_of(at));
    assert_eq!(told, [(WaypointOp::Track, block(arrival))]);

    let end = [arrival[0] + 9.0, arrival[1], arrival[2]];
    p.s.as_guest(0, |s| {
        s.player_velocity_tick();
        s.teleport_to(end);
        s.note_guest_waypoint_view();
    });
    p.s.waypoints_tick();
    assert_eq!(seen(&mut p).iter().map(|w| w.1).collect::<Vec<_>>(), [block(end)]);
    p.s.lan_close();
}

/// A chunk of the view leaves for a guest once the eight around it are there, the others without
/// waiting for it. Fails on the code before (sent beside a chunk still being generated).
#[test]
fn a_chunk_waits_for_those_around_it() {
    let mut t = open("cp06-chunk-edge");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let square: Vec<_> = (-4..=4).flat_map(|x| (-4..=4).map(move |z| (x, z))).collect();
    t.s.load_now(&square);
    t.s.generator.as_mut().expect("the generator of the world").pending.insert((3, 3));
    let sent = |t: &mut T| {
        for _ in 0..3 {
            let all = super::ChunkFlow { desired: 64.0, quota: 64.0, unacked: 0, max_unacked: 10 };
            t.s.lan.as_mut().expect("open").guests[0].chunks = all;
            t.s.as_guest(0, |s| s.send_chunks());
        }
        let _ = guest_packets(&g);
        t.s.as_guest(0, |s| [(1, 1), (2, 1), (2, 2)].map(|p| s.sent.contains(&p)))
    };
    assert_eq!(sent(&mut t), [true, true, false]);
    t.s.generator.as_mut().expect("the generator of the world").pending.remove(&(3, 3));
    assert_eq!(sent(&mut t), [true, true, true]);
}

/// The same when the simulation stops short of the view: the edge of what is sent waits all the same.
/// Fails on the code before (only the neighbours within the simulation counted).
#[test]
fn a_chunk_beyond_the_simulation_waits_too() {
    let mut t = open("cp06-chunk-edge-simulation");
    t.s.on_view_request(4);
    t.s.sim_dist = 2;
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 4);
    let square: Vec<_> = (-6..=6).flat_map(|x| (-6..=6).map(move |z| (x, z))).collect();
    t.s.load_now(&square);
    t.s.generator.as_mut().expect("the generator of the world").pending.insert((6, 0));
    assert!(!t.s.in_loaded_square((0, 0), (6, 0)), "setup: simulated");
    assert!(t.s.wanted_from((0, 0), 4, (6, 0)) && !t.s.wanted_from((0, 0), 4, (7, 0)));
    let sent = |t: &mut T| {
        for _ in 0..3 {
            let all = super::ChunkFlow { desired: 64.0, quota: 64.0, unacked: 0, max_unacked: 10 };
            t.s.lan.as_mut().expect("open").guests[0].chunks = all;
            t.s.as_guest(0, |s| s.send_chunks());
        }
        let _ = guest_packets(&g);
        t.s.as_guest(0, |s| [(4, 0), (5, 0)].map(|p| s.sent.contains(&p)))
    };
    assert_eq!(sent(&mut t), [true, false]);
    t.s.generator.as_mut().expect("the generator of the world").pending.remove(&(6, 0));
    assert_eq!(sent(&mut t), [true, true]);
}

/// A spectator who may load nothing gets the chunks that are there, those of the edge excepted: they wait
/// for the ones around them, which it does not ask for. Fails on the code before (the edge sent as well).
#[test]
fn a_spectator_who_loads_nothing_is_not_sent_the_edge() {
    let mut t = open("cp06-chunk-edge-spectator");
    publish(&mut t, false);
    crate::nbtio::set(&mut t.s.rules, "minecraft:spectators_generate_chunks", rc_proto::nbt::Nbt::Byte(0));
    let g = join(&mut t, "Guest", 2);
    t.s.as_guest(0, |s| s.game_mode = 3);
    let sent = |t: &mut T| {
        for _ in 0..3 {
            let all = super::ChunkFlow { desired: 64.0, quota: 64.0, unacked: 0, max_unacked: 10 };
            t.s.lan.as_mut().expect("open").guests[0].chunks = all;
            t.s.as_guest(0, |s| s.send_chunks());
        }
        let _ = guest_packets(&g);
        t.s.as_guest(0, |s| [(0, 0), (1, 1)].map(|p| s.sent.contains(&p)))
    };
    assert_eq!(sent(&mut t), [true, false]);
    let square: Vec<_> = (0..=2).flat_map(|x| (0..=2).map(move |z| (x, z))).collect();
    t.s.load_now(&square);
    assert_eq!(sent(&mut t), [true, true]);
}

// ---- footsteps ----

/// Position of the installed player carried by `way` in steps of a fifth of a block.
fn walk(s: &mut crate::server::Server, way: f64) {
    for _ in 0..(way / 0.2).round() as usize {
        let before = s.pos;
        s.pos[0] += 0.2;
        s.rec_player_moved(before);
    }
}

/// The others hear the footsteps of a player, quieter than the block's own sound, and it does not: its
/// client plays them. Fails on the code before (a silent walk).
#[test]
fn the_others_hear_the_footsteps_of_a_player() {
    let mut t = open("cp06-footsteps");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let floor = |t: &mut T, block: &str| {
        let state = t.s.default_state(block);
        for x in -2..8 {
            t.s.set_block([x, FLOOR, 0], state, 3);
        }
    };
    floor(&mut t, "minecraft:stone");
    let start = [0.5, f64::from(FLOOR + 1), 0.5];
    let place = |s: &mut crate::server::Server| {
        (s.pos, s.on_ground, s.flying, s.sneaking) = (start, true, false, false);
        (s.mobs.rec.player_move_dist, s.mobs.rec.player_next_step) = (0.0, 0.0);
    };
    place(&mut t.s);
    t.s.as_guest(0, place);
    let _ = (guest_packets(&g), drain(&t));

    // A step every five thirds of a block.
    let step = sound_id(&t, "minecraft:block.stone.step");
    walk(&mut t.s, 5.0);
    let heard = sound_details(&t, &guest_packets(&g));
    assert_eq!(heard, [(step, 0.15, 1.0); 2]);
    assert!(host_sound_ids(&t).is_empty(), "heard twice by the walker");
    t.s.as_guest(0, |s| walk(s, 5.0));
    assert_eq!(host_sound_ids(&t), [step; 2]);
    assert!(sound_details(&t, &guest_packets(&g)).is_empty(), "heard twice by the walker");

    // Snow over the ground: both, the ground muffled. Sneaking: nothing.
    let snow = t.s.default_state("minecraft:snow");
    for x in -2..8 {
        t.s.set_block([x, FLOOR + 1, 0], snow, 3);
    }
    let _ = (guest_packets(&g), drain(&t));
    place(&mut t.s);
    t.s.sneaking = true;
    walk(&mut t.s, 5.0);
    assert!(sound_details(&t, &guest_packets(&g)).is_empty(), "sneaking");
    place(&mut t.s);
    walk(&mut t.s, 2.0);
    let heard = sound_details(&t, &guest_packets(&g));
    assert_eq!(heard.iter().map(|h| h.0).collect::<Vec<_>>(), [sound_id(&t, "minecraft:block.snow.step"), step]);
    assert_eq!((heard[1].1, heard[1].2), (0.05, 0.8));
}

/// On amethyst the chime comes with the step, a second apart at least; in the water, a stroke and the
/// muffled step of the bottom.
#[test]
fn the_others_hear_the_chimes_and_the_strokes_of_a_player() {
    let mut t = open("cp06-chimes");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let _ = guest_packets(&g);
    let amethyst = t.s.default_state("minecraft:amethyst_block");
    let on = [0, FLOOR, 0];
    t.s.pos = [0.5, f64::from(FLOOR + 1), 0.5];
    t.s.mobs.player_ticks = 100;
    let id = |t: &T, name: &str| sound_id(t, name);
    let (step, chime) = (id(&t, "minecraft:block.amethyst_block.step"), id(&t, "minecraft:block.amethyst_block.chime"));
    let mut volumes = Vec::new();
    for (tick, expected) in [(100, vec![step, chime]), (119, vec![step]), (120, vec![step, chime])] {
        t.s.mobs.player_ticks = tick;
        t.s.player_footstep_for_others(on, amethyst);
        let heard = sound_details(&t, &guest_packets(&g));
        assert_eq!(heard.iter().map(|h| h.0).collect::<Vec<_>>(), expected, "tick {tick}");
        volumes.extend(heard.iter().filter(|h| h.0 == chime).map(|h| h.1));
    }
    assert!((volumes[0] - 0.184).abs() < 1.0e-6 && volumes[1] > volumes[0], "{volumes:?}");

    t.s.mobs.rec.player_in_water = true;
    t.s.mobs.player_vel = [0.0, 1.0, 0.0];
    let stone = t.s.default_state("minecraft:stone");
    t.s.player_footstep_for_others(on, stone);
    let heard = sound_details(&t, &guest_packets(&g));
    assert_eq!(
        heard.iter().map(|h| h.0).collect::<Vec<_>>(),
        [id(&t, "minecraft:entity.player.swim"), id(&t, "minecraft:block.stone.step")]
    );
    assert_eq!((heard[0].1, heard[1].1, heard[1].2), (0.35, 0.05, 0.8));
}

// ---- thrown about ----

/// Thrown about (a jump, a push, a knockback), a player is told in the very tick, its velocity first,
/// although the tracker would have waited for the next one; then the ticks go on from there. The velocity
/// it had as the tracking began is not news. Fails on the code before (nothing until the next pass, and
/// never the velocity).
#[test]
fn a_thrown_player_is_told_at_once() {
    let mut tracker = PlayerTracker::new(&at(0.0), "minecraft:overworld");
    let up = [0.0, 0.5, 0.0];
    let thrown = PlayerPlace { vel: up, needs_sync: true, ..at(0.125) };
    let after = PlayerPlace { needs_sync: false, ..thrown };
    let _ = told(&mut tracker, &[at(0.0)]);
    let steps = told(&mut tracker, &[thrown, after]);
    let velocity = crate::mobs::track::lp_quantize(up);
    assert_eq!(steps[0], format!("motion {velocity:?}, move 1 ticks [512, 0, 0] None"));
    assert!(!steps[1].contains("motion"), "{steps:?}");

    let falling = PlayerPlace { vel: [0.0, -0.5, 0.0], ..at(0.0) };
    let mut tracker = PlayerTracker::new(&falling, "minecraft:overworld");
    let steps = told(&mut tracker, &[PlayerPlace { gliding: true, ..falling }]);
    assert!(!steps[0].contains("motion"), "{steps:?}");
}

/// Movement packet of the installed player, `up` blocks above the floor.
fn moves(s: &mut crate::server::Server, up: f64, on_ground: bool) {
    let pos = Some([s.pos[0], f64::from(FLOOR + 1) + up, s.pos[2]]);
    s.handle(crate::input::Input::Move { pos, rot: None, on_ground, horizontal_collision: false });
}

/// A jump, a push, a knockback of the host: the guest is told its velocity in the tick that follows,
/// whichever parity of the tracker it falls on, once. A velocity changed by an impulse tells nobody but
/// the player. Fails on the code before (never told).
#[test]
fn the_others_are_told_how_a_player_is_thrown_whichever_tick_it_is() {
    type Throw = fn(&mut crate::server::Server);
    let jump: Throw = |s| moves(s, 0.42, false);
    let push: Throw = |s| s.player_push([0.25, 0.0, 0.0]);
    let knock: Throw = |s| s.player_knockback(0.4, 1.0, 0.0);
    let impulse: Throw = |s| s.player_impulse([0.25, 0.0, 0.0]);
    let (mut t, g) = beside_the_host("cp06-thrown");
    let id = t.s.player_id;
    for (what, throw, news) in [("jump", jump, true), ("push", push, true), ("knock", knock, true), ("impulse", impulse, false)] {
        // Nine ticks a turn: the two of a throw fall on both parities.
        for turn in 0..2 {
            moves(&mut t.s, 0.0, true);
            for _ in 0..8 {
                server_tick(&mut t);
            }
            // Another velocity each turn: the one told last is not told again.
            let before = [0.0, 0.0, 0.125 * f64::from(turn)];
            t.s.mobs.player_vel = before;
            let _ = (guest_packets(&g), drain(&t));
            throw(&mut t.s);
            let velocity = t.s.mobs.player_vel;
            assert_ne!(velocity, before, "{what}");
            server_tick(&mut t);
            let expected = if news { vec![motion_body(id, velocity)] } else { vec![] };
            assert_eq!(motion_bodies(&t, &g), expected, "{what}, turn {turn}");
        }
    }
}

// ---- hurt ----

/// The damage events the host is told, and the ways to shake.
fn hurts(events: &[Event]) -> (Vec<DamageEvent>, Vec<(i32, f32)>) {
    let damage = events.iter().filter_map(|e| if let Event::Entity(EntityEvent::Damage(d)) = e { Some(*d) } else { None });
    let shake =
        events.iter().filter_map(|e| if let Event::Entity(EntityEvent::Hurt { id, yaw }) = e { Some((*id, *yaw)) } else { None });
    (damage.collect(), shake.collect())
}

/// The same told to a guest.
fn guest_hurts(t: &T, packets: &[Vec<u8>]) -> (Vec<DamageEvent>, Vec<(i32, f32)>) {
    use rc_packets::entity::{read_damage_event, read_hurt_animation};
    let i = ids(t);
    let of = |id: i32| packets.iter().filter(move |p| id_of(p) == id).map(|p| Reader::new(body(p)));
    (
        of(i.damage_event).map(|mut r| read_damage_event(&mut r).expect("damage read back")).collect(),
        of(i.hurt_animation).map(|mut r| read_hurt_animation(&mut r).expect("shake read back")).collect(),
    )
}

fn damage_type(t: &T, name: &str) -> i32 {
    t.s.regs.entries("minecraft:damage_type").iter().position(|e| e == name).expect("a damage type") as i32
}

/// A guest hurt by the host: both are told the damage, its type and who dealt it; the guest alone is told
/// which way to shake, and only for a hit that pushes; the host alone hears it, the guest's client plays
/// its own. Fails on the code before (the shake to everyone, without a direction, and never the damage).
#[test]
fn a_hurt_player_and_the_others_are_told_the_damage() {
    let (mut t, g) = beside_the_host("cp06-damage");
    let (host, id) = (t.s.player_id, guest_id(&t));
    super::tests_g3f05::guest_ready(&mut t, [0.5, f64::from(FLOOR + 1), 3.5]);
    t.s.as_guest(0, |s| s.yaw = 30.0);
    let run = |t: &mut T, command: &str| {
        let _ = (guest_packets(&g), drain(t));
        t.s.as_guest(0, |s| (s.life.vit.cooldown, s.life.vit.health) = (0, 20.0));
        let src = t.s.server_source();
        assert!(t.s.perform(src, command).0, "{command}");
        (drain(t), guest_packets(&g))
    };
    let event = |t: &T, name: &str, by: Option<i32>, pos: Option<[f64; 3]>| {
        vec![DamageEvent { id, source: damage_type(t, name), cause: by, direct: by, pos }]
    };

    // From the north: the host stands at a smaller Z. A yaw of -90 less the one of the player.
    let by_host = format!("damage Guest 2 minecraft:player_attack by {}", super::tests_g3f05::HOST_NAME);
    let (events, packets) = run(&mut t, &by_host);
    let blow = event(&t, "minecraft:player_attack", Some(host), None);
    assert_eq!(hurts(&events), (blow.clone(), vec![]));
    let (damage, shake) = guest_hurts(&t, &packets);
    assert_eq!(damage, blow);
    assert!(matches!(shake[..], [(of, yaw)] if of == id && (yaw + 120.0).abs() < 1.0e-3), "{shake:?}");
    let hurt = sound_id(&t, "minecraft:entity.player.hurt");
    assert_eq!(super::tests_g3f05::sound_ids(&events), [hurt], "by the host");
    assert!(!super::tests_g3f05::sounds_in(&t, &packets).contains(&hurt), "heard twice by the guest");

    // Its hands on a hot thing: nobody behind it, no direction.
    let (events, packets) = run(&mut t, "damage Guest 2 minecraft:cactus");
    let sting = event(&t, "minecraft:cactus", None, None);
    assert_eq!(hurts(&events), (sting.clone(), vec![]));
    assert_eq!(guest_hurts(&t, &packets), (sting, vec![]));

    // The place a command names.
    let (events, _) = run(&mut t, "damage Guest 2 minecraft:mob_attack at 1.0 200.0 2.0");
    assert_eq!(hurts(&events).0, event(&t, "minecraft:mob_attack", None, Some([1.0, 200.0, 2.0])));
}

/// The damage names what touched apart from who is behind it: the arrow and the host, the anvil alone, the
/// primed TNT without an author; for a guest, a pig and a mannequin alike. Fails with the entity being
/// resolved forgotten.
#[test]
fn the_damage_names_what_touched() {
    let (mut t, g) = beside_the_host("cp06-touched");
    let (host, uuid) = (t.s.player_id, t.s.uuid);
    super::tests_g3f05::host_ready(&mut t, [-4.5, f64::from(FLOOR + 1), -4.5]);
    super::tests_g3f05::guest_ready(&mut t, [3.5, f64::from(FLOOR + 1), 0.5]);
    let id = guest_id(&t);
    let told = |t: &mut T| {
        for _ in 0..40 {
            server_tick(t);
            let (damage, _) = guest_hurts(t, &guest_packets(&g));
            let _ = drain(t);
            if !damage.is_empty() {
                return damage;
            }
        }
        panic!("no damage told");
    };
    let y = f64::from(FLOOR) + 2.0;
    let shot = super::tests_projectiles_reach_guests::arrow(&mut t, uuid, [1.0, y, 0.5], [1.5, 0.0, 0.0]);
    let arrow = DamageEvent { id, source: damage_type(&t, "minecraft:arrow"), cause: Some(host), direct: Some(shot), pos: None };
    assert_eq!(told(&mut t), [arrow]);

    let summon = |t: &mut T, what: &str| {
        let src = t.s.server_source();
        assert!(t.s.perform(src, &format!("summon minecraft:{what}")).0, "{what}");
    };
    // An anvil on a pig, away from the players, then one on the guest.
    let floor = FLOOR + 1;
    summon(&mut t, &format!("pig 0.5 {floor} -3.5 {{NoAI:1b}}"));
    let pig = t.s.mobs.list.iter().next().expect("the pig").id;
    let source = damage_type(&t, "minecraft:falling_anvil");
    for (on, x, z) in [(pig, 0.5, -3.5), (id, 3.5, 0.5)] {
        summon(&mut t, &format!("falling_block {x} {} {z} {{BlockState:{{Name:\"minecraft:anvil\"}},Time:1,HurtEntities:1b,FallHurtAmount:2.0f,FallHurtMax:40}}", floor + 4));
        let fallen = Some(t.s.bs.entities.list.last().expect("the anvil").id);
        assert_eq!(told(&mut t), [DamageEvent { id: on, source, cause: fallen, direct: fallen, pos: None }]);
    }

    // A primed TNT that nobody lit, near a mannequin.
    t.s.perform(t.s.server_source(), "kill @e[type=pig]");
    t.s.as_guest(0, |s| s.life.vit.cooldown = 0);
    summon(&mut t, &format!("mannequin -1.5 {floor} 3.5"));
    summon(&mut t, &format!("tnt -0.5 {floor} 3.5 {{fuse:1}}"));
    let tnt = t.s.bs.entities.list.last().expect("the TNT").id;
    let _ = (guest_packets(&g), drain(&t));
    let explosion = damage_type(&t, "minecraft:explosion");
    let damage = told(&mut t);
    assert!(damage.len() >= 2, "the guest and the mannequin: {damage:?}");
    assert!(damage.iter().all(|d| (d.source, d.cause, d.direct) == (explosion, None, Some(tnt))), "{damage:?} by {tnt}");
}

/// Each damage has its own sound, by what the type says; the others hear it, and those who are there when
/// a player dies hear that too.
#[test]
fn the_others_hear_a_player_hurt_and_dying() {
    let (mut t, g) = beside_the_host("cp06-hurt-sounds");
    super::tests_g3f05::host_ready(&mut t, [0.5, f64::from(FLOOR + 1), 0.5]);
    super::tests_g3f05::guest_ready(&mut t, [0.5, f64::from(FLOOR + 1), 3.5]);
    for (ty, amount, sound) in [
        ("minecraft:freeze", 1.0, "minecraft:entity.player.hurt_freeze"),
        ("minecraft:sweet_berry_bush", 1.0, "minecraft:entity.player.hurt_sweet_berry_bush"),
        ("minecraft:campfire", 1.0, "minecraft:entity.player.hurt_on_fire"),
        ("minecraft:drown", 1.0, "minecraft:entity.player.hurt_drown"),
        ("minecraft:generic", 1.0, "minecraft:entity.player.hurt"),
        ("minecraft:generic", 100.0, "minecraft:entity.player.death"),
    ] {
        let _ = (guest_packets(&g), drain(&t));
        t.s.life.vit.cooldown = 0;
        assert!(t.s.hurt(ty, amount), "{ty}");
        let id = sound_id(&t, sound);
        assert!(!host_sound_ids(&t).contains(&id), "{sound} heard twice by the player");
        assert_eq!(super::tests_g3f05::sounds_in(&t, &guest_packets(&g)), [id], "{sound}");
    }
}

/// A guest in a fight: told that it begins before the first blow of a living thing, and that it is over, how
/// long it lasted with it, when it dies. The host hears its voice at its very pitch, and its health waits
/// for the end of its own tick, which tells it at once. Fails on the code before (no word of the fight, a
/// pitch drawn, the health sent with the blow).
#[test]
fn a_fight_is_told_to_the_guest_who_is_in_it() {
    let (mut t, g) = beside_the_host("cp06-fight");
    super::tests_g3f05::guest_ready(&mut t, [0.5, f64::from(FLOOR + 1), 3.5]);
    server_tick(&mut t);
    let i = ids(&t);
    let kinds = |packets: &[Vec<u8>]| {
        let named = [
            (i.player_combat_enter, "enter"),
            (i.player_combat_end, "end"),
            (i.damage_event, "damage"),
            (i.set_health, "health"),
        ];
        let name = |p: &Vec<u8>| named.iter().find(|(id, _)| *id == id_of(p)).map(|(_, n)| *n);
        packets.iter().filter_map(name).collect::<Vec<_>>()
    };
    let blow = |t: &mut T, damage: i32| {
        let _ = (guest_packets(&g), drain(t));
        t.s.as_guest(0, |s| s.life.vit.cooldown = 0);
        let by = super::tests_g3f05::HOST_NAME;
        let src = t.s.server_source();
        assert!(t.s.perform(src, &format!("damage Guest {damage} minecraft:player_attack by {by}")).0);
        kinds(&guest_packets(&g))
    };
    assert_eq!(blow(&mut t, 2), ["enter", "damage"]);
    let voice = |e: &Event| if let Event::Sound(s) = e { Some(s.pitch) } else { None };
    assert_eq!(drain(&t).iter().filter_map(voice).collect::<Vec<_>>(), [1.0]);
    t.s.lan_guests_tick();
    assert_eq!(kinds(&guest_packets(&g)), ["health"]);
    assert_eq!(blow(&mut t, 2), ["damage"], "still the same fight");
    // Hurt within its own tick, by a slime it touches: its health all the same.
    let run = |t: &mut T, command: &str| {
        let src = t.s.server_source();
        assert!(t.s.perform(src, command).0, "{command}");
    };
    t.s.lan_guests_tick();
    let _ = guest_packets(&g);
    let [x, y, z] = t.s.as_guest(0, |s| {
        s.life.vit.cooldown = 0;
        s.pos
    });
    run(&mut t, &format!("summon minecraft:slime {x} {y} {z} {{Size:3}}"));
    t.s.lan_guests_tick();
    assert_eq!(kinds(&guest_packets(&g)), ["damage", "health"]);
    run(&mut t, "kill @e[type=minecraft:slime]");
    for _ in 0..5 {
        t.s.lan_guests_tick();
    }
    let _ = guest_packets(&g);
    t.s.as_guest(0, |s| {
        s.life.vit.cooldown = 0;
        assert!(s.hurt("minecraft:generic", 100.0));
    });
    let packets = guest_packets(&g);
    assert_eq!(kinds(&packets), ["damage", "end"]);
    let end = packets.iter().find(|p| id_of(p) == i.player_combat_end).expect("the end");
    assert_eq!(body(end), [8], "ticks since the first blow");
}

/// The host enters the world long before a guest comes: it is shown without a speed, whatever its weight does
/// to it on the server. Fails with the velocity of the moment.
#[test]
fn the_host_is_first_shown_without_a_speed() {
    let mut t = open("cp06-host-speed");
    publish(&mut t, false);
    t.s.mobs.player_vel = [0.0, -0.5, 0.0];
    let _g = join(&mut t, "Guest", 2);
    t.s.lan_broadcast_players();
    let host = t.s.player_id;
    assert_eq!(t.s.lan.as_ref().expect("open").trackers[&host].last_told().4, [0.0; 3]);
}

/// Thrown along the ground, a player walks for its server, although its client has not moved yet: the others
/// hear it. Fails on the code before (silent until the client's word, and a step too late then).
#[test]
fn a_thrown_player_is_heard_walking() {
    let mut t = open("cp06-thrown-steps");
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let stone = t.s.default_state("minecraft:stone");
    for x in -2..8 {
        t.s.set_block([x, FLOOR, 0], stone, 3);
    }
    let start = [0.5, f64::from(FLOOR + 1), 0.5];
    (t.s.pos, t.s.on_ground, t.s.flying, t.s.sneaking) = (start, true, false, false);
    t.s.player_velocity_tick();
    (t.s.mobs.rec.player_move_dist, t.s.mobs.rec.player_next_step) = (0.0, 0.0);
    let _ = guest_packets(&g);
    t.s.mobs.player_vel[0] = 2.0;
    t.s.player_velocity_tick();
    assert_eq!(t.s.pos, start, "put back");
    assert_eq!(sound_details(&t, &guest_packets(&g)), [(sound_id(&t, "minecraft:block.stone.step"), 0.15, 1.0)]);
}
