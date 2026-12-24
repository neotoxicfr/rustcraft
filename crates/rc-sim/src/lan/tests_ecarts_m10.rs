//! Rights and modes of the players of the integrated server, their arrival and departure, the
//! waypoints of every world.

use rc_client::{EntityEvent, Event};
use rc_proto_v777::waypoint::{WaypointOp, WaypointPos};

use super::rights::{HostState, Lan, WorldOptions};
use super::tests_g3f05::{FLOOR, G, T, drain, guest_packets, id_of, ids, join, open, publish};
use super::tests_waypoints::{about, guest_waypoints, host_waypoints};
use crate::dims::NETHER;

/// The world options screen applied, then one read of the requests.
fn apply(t: &mut T, changes: WorldOptions) {
    t.s.world_options_req.lock().unwrap().push(changes);
    t.s.lan_requests();
}

fn command(t: &mut T, line: &str) -> (bool, i32) {
    let mut src = t.s.player_source();
    src.level = 4;
    t.s.perform(src, line)
}

/// Permission levels announced to the host among `events`.
fn levels(t: &T, events: &[Event]) -> Vec<i8> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Entity(EntityEvent::Event { id, event }) if *id == t.s.player_id => Some(*event),
            _ => None,
        })
        .collect()
}

fn mode_of_guest(t: &T, seat: usize) -> i32 {
    t.s.lan.as_ref().unwrap().guests[seat].ctx.as_ref().unwrap().game_mode
}

/// "Allow Commands" of the options screen: written in the world, rights and command tree sent
/// back at once; taken away, the host in creative goes back to the world's survival, without a
/// line in the chat.
#[test]
fn turning_commands_on_and_off_changes_the_rights_of_the_host() {
    let mut t = open("m10-commands");
    assert_eq!((t.s.cmd.op, t.s.level.allow_commands), (0, false));
    apply(&mut t, WorldOptions { allow_commands: Some(true), ..Default::default() });
    let events = drain(&t);
    assert_eq!(levels(&t, &events), [28], "owner of a world with commands");
    assert!(events.iter().any(|e| matches!(e, Event::Commands(_))), "command tree sent again");
    let saved = |t: &T| t.s.level.root.get("Data").and_then(|d| crate::nbtio::int(d, "allowCommands"));
    assert_eq!(saved(&t), Some(1));
    t.s.player_command("gamemode creative");
    assert_eq!(t.s.game_mode, 1, "command accepted");
    drain(&t);

    apply(&mut t, WorldOptions { allow_commands: Some(false), ..Default::default() });
    let events = drain(&t);
    assert_eq!(levels(&t, &events), [24]);
    assert_eq!(saved(&t), Some(0));
    assert_eq!(t.s.game_mode, 0, "without rights: the world's default mode");
    assert!(!events.iter().any(|e| matches!(e, Event::Chat { .. })), "nothing in the chat");
    t.s.player_command("gamemode creative");
    assert_eq!(t.s.game_mode, 0, "command refused");
}

/// The mode of the host itself changes without rights and without a message; the screen applies
/// the default mode first.
#[test]
fn the_personal_mode_needs_no_rights_and_says_nothing() {
    let mut t = open("m10-personal");
    apply(&mut t, WorldOptions { default_mode: Some(2), personal_mode: Some(1), ..Default::default() });
    assert_eq!((t.s.level.game_type, t.s.game_mode), (2, 1));
    let events = drain(&t);
    let modes: Vec<f32> = events
        .iter()
        .filter_map(|e| match e {
            Event::GameEvent { kind: 3, param } => Some(*param),
            _ => None,
        })
        .collect();
    assert_eq!(modes, [2.0, 1.0], "the world's mode imposed on a host without rights, then the wanted one");
    assert!(!events.iter().any(|e| matches!(e, Event::Chat { .. })));
}

/// The default mode of an open world reaches the guests without rights who are already there: by
/// the screen, then by the command, which returns how many players changed; the host has rights.
#[test]
fn the_default_mode_reaches_the_guests_in_game() {
    let mut t = open("m10-default");
    t.s.set_allow_commands(true);
    publish(&mut t, false);
    let _guest = join(&mut t, "Guest", 2);
    apply(&mut t, WorldOptions { default_mode: Some(2), ..Default::default() });
    assert_eq!((t.s.game_mode, mode_of_guest(&t, 0)), (0, 2));
    assert_eq!(command(&mut t, "defaultgamemode survival"), (true, 1), "one player changed");
    assert_eq!((t.s.game_mode, mode_of_guest(&t, 0)), (0, 0));
    assert_eq!(command(&mut t, "defaultgamemode survival"), (true, 0), "already in that mode");
    // Not imposed: nobody moves, the command counts nobody.
    apply(&mut t, WorldOptions { force_mode: Some(false), ..Default::default() });
    assert_eq!(command(&mut t, "defaultgamemode creative"), (true, 0));
    assert_eq!(mode_of_guest(&t, 0), 0);
    // Imposed again: at once, on the guests already there.
    apply(&mut t, WorldOptions { force_mode: Some(true), ..Default::default() });
    assert_eq!((t.s.game_mode, mode_of_guest(&t, 0)), (0, 1));
    // Guests given the commands keep their mode.
    apply(&mut t, WorldOptions { guest_commands: Some(true), ..Default::default() });
    assert_eq!(command(&mut t, "defaultgamemode survival"), (true, 0));
    assert_eq!(mode_of_guest(&t, 0), 1);
    // Taken back: the imposed mode comes back with it.
    apply(&mut t, WorldOptions { guest_commands: Some(false), ..Default::default() });
    assert_eq!(mode_of_guest(&t, 0), 0);
}

/// A guest whose file says creative enters a survival world opened by `/publish`: in survival.
/// With the commands granted, in a hardcore world or without the imposed mode: in creative.
#[test]
fn a_guest_enters_in_the_worlds_mode() {
    let mut t = open("m10-guest-mode");
    t.s.set_allow_commands(true);
    let (opened, port) = command(&mut t, "publish false");
    assert!(opened && port > 0);
    let _first = join(&mut t, "Guest", 2);
    let back = |t: &mut T| {
        t.s.as_guest(0, |sv| sv.set_game_mode(1));
        t.s.lan_leave(0);
        let g = join(t, "Guest", 2);
        assert!(guest_packets(&g).iter().any(|p| id_of(p) == ids(t).login));
        mode_of_guest(t, 0)
    };
    assert_eq!(back(&mut t), 0, "mode imposed by default");
    t.s.level.hardcore = true;
    assert_eq!(back(&mut t), 1, "never in hardcore");
    t.s.level.hardcore = false;
    t.s.rights.guest_commands = true;
    assert_eq!(back(&mut t), 1, "never on a guest with rights");
    t.s.rights.guest_commands = false;
    t.s.rights.force_mode = false;
    assert_eq!(back(&mut t), 1, "not imposed");
}

/// What the client reads of its server: the port as soon as a command opens the world, and none
/// once closed; the guests' access outlives the closing.
#[test]
fn the_client_reads_the_state_of_its_server() {
    let mut t = open("m10-state");
    t.s.set_allow_commands(true);
    let closed = HostState { allow_commands: true, force_mode: true, ..Default::default() };
    assert_eq!(t.s.read_host_state(), closed);
    let (_, port) = command(&mut t, "publish true");
    let open = HostState { guest_commands: true, port: Some(port as u16), ..closed };
    assert_eq!(t.s.read_host_state(), open);
    assert_eq!(command(&mut t, "unpublish"), (true, 1));
    assert_eq!(t.s.read_host_state(), HostState { port: None, ..open });
    t.s.publish_host_state();
    assert_eq!(*t.s.host_state.lock().unwrap(), HostState { port: None, ..open });
    // The screen opens it again on a free port, then closes it.
    apply(&mut t, WorldOptions { lan: Some(Lan::Open(0)), ..Default::default() });
    assert!(t.s.read_host_state().port.is_some());
    apply(&mut t, WorldOptions { lan: Some(Lan::Closed), ..Default::default() });
    assert_eq!(t.s.read_host_state().port, None);
}

// ---- waypoints ------------------------------------------------------------------------------

/// The host at the spawn and one guest per place of `at`, ready to play, the first tick of their
/// entities done, their waypoints told.
fn with_guests(tag: &str, at: &[[f64; 3]]) -> (T, Vec<G>) {
    let mut t = open(tag);
    publish(&mut t, true);
    let guests: Vec<G> = (0..at.len()).map(|k| join(&mut t, &format!("Guest{k}"), 2)).collect();
    for (k, pos) in at.iter().enumerate() {
        let c = t.s.lan.as_mut().unwrap().guests[k].ctx.as_mut().unwrap();
        (c.loaded, c.teleport, c.pos, c.last_good) = (true, None, *pos, *pos);
    }
    t.s.tick += 1;
    t.s.waypoints_tick();
    forget_waypoints(&t, &guests);
    (t, guests)
}

fn forget_waypoints(t: &T, guests: &[G]) {
    host_waypoints(t);
    guests.iter().for_each(|g| drop(guest_waypoints(t, &g.from)));
}

fn uuid_of_guest(t: &T, seat: usize) -> u128 {
    t.s.lan.as_ref().unwrap().guests[seat].uuid
}

/// Player `name` sent to the Nether by a command of the host.
fn to_nether(t: &mut T, name: &str, at: [i32; 3]) {
    let [x, y, z] = at;
    let (moved, _) = command(t, &format!("execute in minecraft:the_nether run tp {name} {x}.5 {y} {z}.5"));
    assert!(moved, "{name} not moved");
}

const GONE: (WaypointOp, WaypointPos) = (WaypointOp::Untrack, WaypointPos::Empty);

const NEAR: [f64; 3] = [0.5, FLOOR as f64 + 1.0, 3.5];

/// A change of world ends the waypoints on both sides, told once to each: the client keeps its
/// waypoints from one world to the next. Before: nothing was sent, a dead point stayed on the bar
/// of both.
#[test]
fn a_player_changing_world_leaves_no_waypoint_behind() {
    let (mut t, g) = with_guests("m10-left-world", &[NEAR]);
    let (host, guest) = (t.s.uuid, uuid_of_guest(&t, 0));
    let host_name = t.s.name.clone();
    to_nether(&mut t, &host_name, [0, 80, 0]);
    assert_eq!(t.s.dim.name, NETHER);
    t.s.waypoints_tick();
    assert_eq!(about(&guest_waypoints(&t, &g[0].from), host), [GONE], "the guest who stays");
    assert_eq!(about(&host_waypoints(&t), guest), [GONE], "the host who leaves");
    to_nether(&mut t, "Guest0", [4, 80, 0]);
    t.s.waypoints_tick();
    let shown = |x: i32| [(WaypointOp::Track, WaypointPos::Block([x, 80, 0]))];
    assert_eq!(about(&guest_waypoints(&t, &g[0].from), host), shown(0), "together again");
    assert_eq!(about(&host_waypoints(&t), guest), shown(4));
}

/// Two guests in a world the host is not in see each other; the host sees neither, whatever the
/// passes. Before: only the host's world had waypoints.
#[test]
fn guests_see_each_other_in_a_world_without_the_host() {
    let (mut t, g) = with_guests("m10-other-world", &[NEAR, [2.5, NEAR[1], 3.5]]);
    let players = [t.s.uuid, uuid_of_guest(&t, 0), uuid_of_guest(&t, 1)];
    to_nether(&mut t, "Guest0", [0, 80, 0]);
    to_nether(&mut t, "Guest1", [4, 80, 0]);
    forget_waypoints(&t, &g);
    t.s.waypoints_tick();
    let shown = |x: i32| vec![(WaypointOp::Track, WaypointPos::Block([x, 80, 0]))];
    let (a, b) = (guest_waypoints(&t, &g[0].from), guest_waypoints(&t, &g[1].from));
    assert_eq!([about(&a, players[0]), about(&a, players[2])], [vec![], shown(4)]);
    assert_eq!([about(&b, players[0]), about(&b, players[1])], [vec![], shown(0)]);
    assert!(host_waypoints(&t).is_empty(), "the host alone in its world");
    t.s.waypoints_tick();
    assert!(guest_waypoints(&t, &g[0].from).is_empty(), "nothing moved");
}

/// `/waypoint list` in another world names the players standing there too; modified from the
/// overworld, a player of the Nether is tracked (and listed) in the overworld, at its place in
/// the Nether, and its connections in the Nether keep the icon they were made with.
#[test]
fn waypoint_commands_act_on_the_world_they_run_in() {
    let (mut t, g) = with_guests("m10-waypoint-command", &[NEAR, [2.5, NEAR[1], 3.5]]);
    to_nether(&mut t, "Guest0", [0, 80, 0]);
    to_nether(&mut t, "Guest1", [4, 80, 0]);
    t.s.waypoints_tick();
    let in_nether = "execute in minecraft:the_nether run waypoint list";
    assert_eq!(command(&mut t, in_nether), (true, 2), "both guests");
    assert_eq!(command(&mut t, "waypoint list"), (true, 1), "the host");
    forget_waypoints(&t, &g);

    assert!(command(&mut t, "waypoint modify Guest0 color red").0);
    let guest = uuid_of_guest(&t, 0);
    let told = host_waypoints(&t);
    assert_eq!(about(&told, guest), [(WaypointOp::Track, WaypointPos::Block([0, 80, 0]))]);
    assert_eq!(told[0].color, Some(0xFF_5555));
    assert_eq!(command(&mut t, "waypoint list"), (true, 2), "tracked in the overworld too");
    t.s.waypoints_tick();
    assert!(guest_waypoints(&t, &g[1].from).is_empty(), "its waypoint in the Nether untouched");

    // Its own moves are told in its world only; the host's next packet brings the new place.
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap().pos[0] = 1.5;
    t.s.waypoints_tick();
    assert!(about(&host_waypoints(&t), guest).is_empty(), "moved in another world");
    assert_eq!(about(&guest_waypoints(&t, &g[1].from), guest), [(WaypointOp::Update, WaypointPos::Block([1, 80, 0]))]);
    t.s.waypoints.note_movement_packet(t.s.player_id);
    t.s.waypoints_tick();
    assert_eq!(about(&host_waypoints(&t), guest), [(WaypointOp::Update, WaypointPos::Block([1, 80, 0]))]);

    // Back in the overworld for real: made again there, ended in the Nether.
    let back = format!("execute in minecraft:overworld run tp Guest0 0.5 {} 3.5", FLOOR + 1);
    assert!(command(&mut t, &back).0);
    t.s.waypoints_tick();
    let place = WaypointPos::Block([0, FLOOR + 1, 3]);
    assert_eq!(about(&host_waypoints(&t), guest), [(WaypointOp::Track, place)]);
    assert_eq!(about(&guest_waypoints(&t, &g[1].from), guest), [GONE]);
    assert_eq!(command(&mut t, "waypoint list"), (true, 2), "listed once");
}

/// The team of a player of another world: joined, its waypoint is made again where it stands
/// only; modified, it is made in every world, the ones the player is not in included (a point
/// from the Nether on the host's bar), without being tracked there.
#[test]
fn a_team_change_reaches_the_other_worlds() {
    let (mut t, g) = with_guests("m10-team", &[NEAR, [2.5, NEAR[1], 3.5]]);
    to_nether(&mut t, "Guest0", [0, 80, 0]);
    to_nether(&mut t, "Guest1", [4, 80, 0]);
    t.s.waypoints_tick();
    forget_waypoints(&t, &g);
    let guest = uuid_of_guest(&t, 0);
    let shown = [(WaypointOp::Track, WaypointPos::Block([0, 80, 0]))];
    assert!(command(&mut t, "team add reds").0);
    assert!(command(&mut t, "team join reds Guest0").0);
    t.s.waypoints_tick();
    assert_eq!(about(&guest_waypoints(&t, &g[1].from), guest), shown);
    assert!(host_waypoints(&t).is_empty(), "joining stays in its world");

    assert!(command(&mut t, "team modify reds color red").0);
    t.s.waypoints_tick();
    let (host, other) = (host_waypoints(&t), guest_waypoints(&t, &g[1].from));
    assert_eq!([about(&host, guest), about(&other, guest)], [shown, shown]);
    assert_eq!([host[0].color, other[0].color], [Some(0xFF_5555); 2]);
    assert_eq!(command(&mut t, "waypoint list"), (true, 1), "not tracked in the overworld");
    // The host leaves: that waypoint ends with the others.
    let host_name = t.s.name.clone();
    to_nether(&mut t, &host_name, [8, 80, 0]);
    assert_eq!(about(&host_waypoints(&t), guest), [GONE]);
}

/// A player that has just entered shows once its entity has ticked, whether or not its client has
/// finished loading; one that changes world shows at once (same entity). Before: only once its
/// client had loaded (or after 3 seconds).
#[test]
fn an_arriving_player_shows_after_its_first_tick() {
    let mut t = open("m10-first-tick");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest0", 2);
    let guest = uuid_of_guest(&t, 0);
    let pass = |t: &mut T| {
        t.s.waypoints.note_movement_packet(t.s.player_id);
        t.s.waypoints_tick();
        about(&host_waypoints(t), guest).len()
    };
    t.s.waypoints.note_movement_packet(t.s.player_id);
    t.s.waypoints_sync();
    assert!(about(&host_waypoints(&t), guest).is_empty(), "before its first tick");
    let loading = |t: &T| !t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap().loaded;
    assert!(loading(&t));
    assert_eq!(pass(&mut t), 1, "its client still loading");
    let host_name = t.s.name.clone();
    to_nether(&mut t, &host_name, [0, 80, 0]);
    to_nether(&mut t, "Guest0", [4, 80, 0]);
    host_waypoints(&t);
    t.s.waypoints_tick();
    assert!(loading(&t));
    assert_eq!(about(&host_waypoints(&t), guest).len(), 1, "same tick, same entity");
}

/// A dead player leaves the bar of the others, and theirs leaves its own, when its body is removed
/// (20 ticks); both come back with the respawn. Before: the point of the dead stayed until it
/// respawned.
#[test]
fn a_dead_player_leaves_the_locator_bar() {
    let (mut t, g) = with_guests("m10-dead", &[NEAR]);
    let (host, guest) = (t.s.uuid, uuid_of_guest(&t, 0));
    let death = |t: &mut T, ticks: i32| {
        let vit = &mut t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap().vit;
        (vit.dead, vit.health, vit.death_time) = (true, 0.0, ticks);
        t.s.waypoints_tick();
    };
    death(&mut t, 19);
    assert!(host_waypoints(&t).is_empty(), "the body still lies there");
    death(&mut t, 20);
    assert_eq!(about(&host_waypoints(&t), guest), [GONE]);
    assert_eq!(about(&guest_waypoints(&t, &g[0].from), host), [GONE], "its own bar");
    t.s.as_guest(0, |s| s.perform_respawn());
    t.s.waypoints_sync();
    let place = |t: &T| WaypointPos::Block(crate::mobs::mth::block_of(t.s.pos));
    assert_eq!(about(&guest_waypoints(&t, &g[0].from), host), [(WaypointOp::Track, place(&t))], "at once for the respawned");
    assert!(about(&host_waypoints(&t), guest).is_empty(), "new entity, not ticked yet");
    t.s.waypoints.note_movement_packet(t.s.player_id);
    t.s.waypoints_tick();
    assert_eq!(about(&host_waypoints(&t), guest).len(), 1);
}

// ---- spectators -----------------------------------------------------------------------------

/// Entities the host's camera was put on by a spectator's click on `id`.
fn cameras_after_click(t: &mut T, id: i32) -> Vec<i32> {
    drain(t);
    t.s.on_spectator_action(Some(id));
    drain(t).iter().filter_map(|e| if let Event::SetCamera(id) = e { Some(*id) } else { None }).collect()
}

/// A spectator clicking another player looks through its eyes and rides along with it, until it
/// leaves; a click on another spectator does nothing. Before: another player was never found.
#[test]
fn a_spectator_looks_through_another_player() {
    let (mut t, _g) = with_guests("m10-spectate-player", &[[2.5, NEAR[1], 0.5]]);
    let id = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap().player_id;
    (t.s.loaded, t.s.game_mode) = (true, 3);
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap().game_mode = 3;
    assert!(cameras_after_click(&mut t, id).is_empty(), "a spectator cannot be aimed at");
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap().game_mode = 0;
    assert_eq!(cameras_after_click(&mut t, id), [id]);
    let at = [3.5, NEAR[1], 1.5];
    let c = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
    (c.pos, c.yaw) = (at, 40.0);
    t.s.spectator_camera_tick();
    assert_eq!((t.s.pos, t.s.yaw), (at, 40.0), "along with the player");
    t.s.lan_leave(0);
    t.s.spectator_camera_tick();
    assert_eq!(t.s.spectated_entity(), None, "the player left the game");
}

/// What a spectator's click can aim at among the entities the commands do not list, and the
/// decorations left out before (mannequin, cushion): the projectiles only when they can be hit back.
#[test]
fn a_spectator_looks_through_what_can_be_aimed_at() {
    let mut t = open("m10-spectate-entities");
    (t.s.loaded, t.s.game_mode) = (true, 3);
    let every_id = |t: &T| -> std::collections::BTreeSet<i32> {
        let sim = t.s.bs.entities.list.iter().map(|e| e.id);
        let flying = t.s.proj.list.iter().map(|p| p.id);
        sim.chain(flying).chain(t.s.all_ents().into_iter().map(|e| t.s.ent_id(e))).collect()
    };
    let cases = [
        ("tnt", true),
        ("falling_block", true),
        ("fireball", true),
        ("wind_charge", true),
        ("breeze_wind_charge", true),
        ("shulker_bullet", true),
        ("small_fireball", false),
        ("snowball", false),
        ("mannequin", true),
        ("cushion", true),
    ];
    for (kind, aimable) in cases {
        let before = every_id(&t);
        let at = t.s.pos;
        assert!(command(&mut t, &format!("summon minecraft:{kind} ~2 ~ ~ {{NoGravity:1b}}")).0, "summon {kind}");
        let new: Vec<i32> = every_id(&t).difference(&before).copied().collect();
        let [id] = new[..] else { panic!("{kind}: {new:?}") };
        let cameras = cameras_after_click(&mut t, id);
        assert_eq!(cameras, if aimable { vec![id] } else { vec![] }, "{kind}");
        t.s.set_camera(None);
        t.s.pos = at;
        t.s.teleport = None;
    }
    // The camera comes back once the entity is gone.
    let tnt = t.s.bs.entities.list.iter().find(|e| matches!(e.kind, crate::blocks::entities::EntKind::Tnt(_))).unwrap().id;
    assert_eq!(cameras_after_click(&mut t, tnt), [tnt]);
    t.s.spectator_camera_tick();
    assert!(t.s.spectated_entity().is_some(), "the TNT still burns");
    t.s.bs.entities.list.clear();
    t.s.spectator_camera_tick();
    assert_eq!(t.s.spectated_entity(), None);
}

// ---- commands -------------------------------------------------------------------------------

/// `execute if loaded` asks for a chunk where the entities live, not only one the player sees:
/// false beyond the simulation distance, true again once the chunk is forced.
#[test]
fn execute_if_loaded_needs_a_ticking_chunk() {
    let mut t = open("m10-if-loaded");
    (t.s.view, t.s.sim_dist) = (8, 2);
    t.s.load_now(&[(1, 0), (6, 0)]);
    let far = [6 * 16, FLOOR, 0];
    assert!(t.s.is_loaded(far), "setup: seen");
    let loaded = |t: &mut T, x: i32| command(t, &format!("execute if loaded {x} {FLOOR} 0"));
    assert_eq!(loaded(&mut t, 16), (true, 1));
    assert_eq!(loaded(&mut t, 6 * 16), (false, 0), "seen, not simulated");
    assert!(command(&mut t, "forceload add 96 0").0);
    assert_eq!(loaded(&mut t, 6 * 16), (true, 1), "forced");
}

/// The lines a command tells its source go to the player it runs as, not to the one who typed it.
#[test]
fn a_command_run_as_another_player_answers_that_player() {
    let (mut t, g) = with_guests("m10-run-as", &[NEAR]);
    let chat = ids(&t).system_chat;
    let read_by_guest = |g: &G| guest_packets(g).iter().filter(|p| id_of(p) == chat).count();
    let read_by_host = |t: &T| drain(t).iter().filter(|e| matches!(e, Event::Chat { .. })).count();
    read_by_guest(&g[0]);
    read_by_host(&t);
    assert!(command(&mut t, "version").0);
    let lines = read_by_host(&t);
    assert!(lines > 0 && read_by_guest(&g[0]) == 0, "setup: the host reads its own answer");
    assert!(command(&mut t, "execute as Guest0 run version").0);
    assert_eq!((read_by_guest(&g[0]), read_by_host(&t)), (lines, 0));
}

// ---- checks of the movements ----------------------------------------------------------------

/// Guest0 riding what `summon` makes two blocks from it.
fn guest_riding(tag: &str, summon: &str) -> (T, Vec<G>) {
    let (mut t, g) = with_guests(tag, &[NEAR]);
    let (x, y) = (NEAR[0] + 2.0, NEAR[1]);
    let (kind, data) = summon.split_once(' ').unwrap_or((summon, "{}"));
    assert!(command(&mut t, &format!("summon {kind} {x} {y} {} {data}", NEAR[2])).0, "{summon}");
    assert!(command(&mut t, &format!("ride Guest0 mount @e[type={kind},limit=1]")).0, "mounted on {kind}");
    t.s.as_guest(0, |s| s.teleport = None);
    guest_packets(&g[0]);
    (t, g)
}

/// Where the root vehicle of the installed player stands.
fn vehicle_place(s: &crate::server::Server) -> [f64; 3] {
    let id = s.player_vehicle_id().expect("riding");
    s.mob_ref(id).map(|m| m.pos()).or_else(|| s.cart_ref(id).map(|c| c.pos)).unwrap()
}

/// Places the client was told its vehicle is at (`move_vehicle`).
fn sent_back(t: &T, g: &G) -> usize {
    let id = ids(t).move_vehicle;
    guest_packets(g).iter().filter(|p| id_of(p) == id).count()
}

/// The vehicle a guest pilots is refused more than 10 blocks from where it started the tick, in one
/// packet or in several; the next tick starts again from where it stands. Before: any distance.
#[test]
fn a_vehicle_sent_too_far_by_a_guest_goes_back() {
    let horse = "minecraft:horse {Tame:1b,NoAI:1b,equipment:{saddle:{id:\"minecraft:saddle\"}}}";
    for (tag, summon) in [("m10-boat-speed", "minecraft:oak_boat"), ("m10-horse-speed", horse)] {
        let (mut t, g) = guest_riding(tag, summon);
        // Along x, from where the vehicle stands: the place it holds after the packet.
        let push = |t: &mut T, far: f64| {
            t.s.as_guest(0, |s| {
                let from = vehicle_place(s);
                s.move_vehicle([from[0] + far, from[1], from[2]], 0.0, 0.0, true);
                vehicle_place(s)[0] - from[0]
            })
        };
        assert_eq!((push(&mut t, 11.0), sent_back(&t, &g[0])), (0.0, 1), "{summon}: 11 blocks at once");
        assert_eq!((push(&mut t, 6.0), sent_back(&t, &g[0])), (6.0, 0), "{summon}");
        assert_eq!((push(&mut t, 6.0), sent_back(&t, &g[0])), (0.0, 1), "{summon}: 12 blocks in the tick");
        t.s.as_guest(0, |s| {
            let at = vehicle_place(s);
            s.mobs.mounts.riding.start_from(at); // what the player's tick does
        });
        assert_eq!((push(&mut t, 6.0), sent_back(&t, &g[0])), (6.0, 0), "{summon}: next tick");
    }
}

/// The tick of a guest is where the check of its vehicle starts again.
#[test]
fn the_tick_of_a_guest_starts_its_vehicle_check_again() {
    let (mut t, _g) = guest_riding("m10-boat-tick", "minecraft:oak_boat");
    t.s.as_guest(0, |s| s.mobs.mounts.riding.first_good = [1000.0; 3]);
    t.s.game_tick();
    t.s.as_guest(0, |s| {
        let (at, start) = (vehicle_place(s), s.mobs.mounts.riding.first_good);
        assert!((0..3).all(|k| (at[k] - start[k]).abs() < 1.0), "{at:?} {start:?}");
    });
}

/// The host's vehicle is not checked.
#[test]
fn the_boat_of_the_host_is_not_checked() {
    let mut t = open("m10-host-boat");
    assert!(command(&mut t, "summon minecraft:oak_boat ~2 ~ ~").0);
    let me = t.s.name.clone();
    assert!(command(&mut t, &format!("ride {me} mount @e[type=minecraft:oak_boat,limit=1]")).0);
    (t.s.loaded, t.s.teleport) = (true, None);
    let from = vehicle_place(&t.s);
    let to = [from[0] + 11.0, from[1], from[2]];
    t.s.move_vehicle(to, 0.0, 0.0, true);
    assert_eq!(vehicle_place(&t.s), to);
}

/// A guest that says where a minecart it does not pilot goes is told where it is: at once more than
/// a block away, otherwise once every 20 ticks. Before: no answer.
#[test]
fn a_guest_moving_a_vehicle_it_does_not_pilot_is_told_where_it_is() {
    let (mut t, g) = guest_riding("m10-false-pilot", "minecraft:minecart");
    let push = |t: &mut T, far: f64| {
        t.s.as_guest(0, |s| {
            let from = vehicle_place(s);
            s.move_vehicle([from[0] + far, from[1], from[2]], 0.0, 0.0, true);
            assert_eq!(vehicle_place(s), from);
        });
        sent_back(t, &g[0])
    };
    t.s.tick = 100;
    assert_eq!(push(&mut t, 0.5), 1);
    assert_eq!(push(&mut t, 0.5), 0, "already told");
    assert_eq!(push(&mut t, 1.5), 1, "too far");
    t.s.tick = 120;
    assert_eq!(push(&mut t, 0.5), 0);
    t.s.tick = 121;
    assert_eq!(push(&mut t, 0.5), 1);
}

/// Thrown by a wind charge, a player goes where its client says for a while, even across what the
/// replay of its move stops at. Before: sent back.
#[test]
fn a_thrown_player_is_believed() {
    for (grace, creative, believed) in [(0, false, false), (10, false, true), (0, true, true)] {
        let mut t = open("m10-thrown");
        (t.s.loaded, t.s.teleport, t.s.on_ground) = (true, None, true);
        t.s.game_mode = i32::from(creative);
        let start = [0.5, f64::from(FLOOR + 1), 0.5];
        (t.s.pos, t.s.last_good) = (start, start);
        let y = FLOOR + 1;
        assert!(command(&mut t, &format!("fill 2 {y} 0 2 {} 0 minecraft:stone", y + 1)).0);
        t.s.life.vit.impulse_grace = grace;
        let beyond = [4.5, start[1], 0.5];
        t.s.on_move(Some(beyond), None, true, false);
        assert_eq!(t.s.pos, if believed { beyond } else { start }, "grace {grace}, creative {creative}");
    }
}

/// Movements no client of the game sends end the connection: a place or a rotation that is not a
/// number, and a guest's second position before the end of its client's tick. Before: ignored.
#[test]
fn impossible_movements_end_the_connection() {
    use crate::input::Input;
    let at = |x: f64, yaw: f32| Input::Move {
        pos: Some([x, NEAR[1], NEAR[2]]),
        rot: Some((yaw, 0.0)),
        on_ground: true,
        horizontal_collision: false,
    };
    let kicked_by = |inputs: Vec<Input>| {
        let (mut t, g) = with_guests("m10-impossible", &[NEAR]);
        guest_packets(&g[0]);
        t.s.as_guest(0, |s| inputs.into_iter().for_each(|i| s.handle(i)));
        let key = b"multiplayer.disconnect.invalid_player_movement";
        let told = guest_packets(&g[0]).iter().any(|p| p.windows(key.len()).any(|w| w == key));
        assert_eq!(t.s.lan.as_ref().unwrap().guests[0].gone, told);
        told
    };
    assert!(kicked_by(vec![at(f64::NAN, 0.0)]));
    assert!(kicked_by(vec![at(NEAR[0], f32::INFINITY)]));
    assert!(kicked_by(vec![at(NEAR[0], 0.0), at(NEAR[0], 0.0)]), "two positions in a tick");
    assert!(!kicked_by(vec![at(NEAR[0], 0.0), Input::TickEnd, at(NEAR[0], 0.0)]));

    let (mut t, g) = guest_riding("m10-impossible-boat", "minecraft:oak_boat");
    t.s.as_guest(0, |s| s.move_vehicle([f64::NAN; 3], 0.0, 0.0, true));
    let key = b"multiplayer.disconnect.invalid_vehicle_movement";
    assert!(guest_packets(&g[0]).iter().any(|p| p.windows(key.len()).any(|w| w == key)));
}

// ---- arrival and departure ------------------------------------------------------------------

/// Index of the first event `test` accepts.
fn first(events: &[Event], test: impl Fn(&Event) -> bool) -> Option<usize> {
    events.iter().position(test)
}

fn says(e: &Event, key: &str) -> bool {
    matches!(e, Event::Chat { component, .. }
        if matches!(&component.content, rc_text::Content::Translate { key: k, .. } if k == key))
}

/// The server of a world checks its players' accounts: the player list shows their heads.
#[test]
fn login_announces_an_online_server() {
    let mut t = open("m10-online");
    drain(&t);
    t.s.join();
    let online = drain(&t).iter().find_map(|e| if let Event::Joined { login, .. } = e { Some(login.online_mode) } else { None });
    assert_eq!(online, Some(true));
}

/// Another version is "incompatible", "outdated" only before 1.16.5.
#[test]
fn a_client_of_another_version_reads_why() {
    let read = [753, 754, 776, 778].map(crate::lan::conn::wrong_version);
    let incompatible = "multiplayer.disconnect.incompatible";
    assert_eq!(read, ["multiplayer.disconnect.outdated_client", incompatible, incompatible, incompatible]);
}

/// Nobody is there to read the host's arrival, and a guest does not read its own: those already in
/// the game do.
#[test]
fn only_those_already_there_read_an_arrival() {
    const JOINED: &str = "multiplayer.player.joined";
    let mut t = open("m10-arrival-lines");
    drain(&t);
    t.s.join();
    assert_eq!(first(&drain(&t), |e| says(e, JOINED)), None, "opening a world");
    publish(&mut t, false);
    let chat = ids(&t).system_chat;
    let read_by = |g: &G| {
        let told = |p: &Vec<u8>| id_of(p) == chat && p.windows(JOINED.len()).any(|w| w == JOINED.as_bytes());
        guest_packets(g).iter().filter(|p| told(p)).count()
    };
    let a = join(&mut t, "Guest0", 2);
    assert!(first(&drain(&t), |e| says(e, JOINED)).is_some(), "the host reads it");
    assert_eq!(read_by(&a), 0, "not the newcomer");
    let b = join(&mut t, "Guest1", 2);
    assert_eq!((read_by(&a), read_by(&b)), (1, 0));
}

/// A departure is told before the player goes away from the world and from the list.
#[test]
fn a_departure_is_told_first() {
    let (mut t, g) = with_guests("m10-departure", &[NEAR]);
    let id = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap().player_id;
    drop(g);
    drain(&t);
    t.s.lan_leave(0);
    let events = drain(&t);
    let told = first(&events, |e| says(e, "multiplayer.player.left")).expect("told");
    let gone = first(&events, |e| matches!(e, Event::Entity(EntityEvent::Remove(ids)) if ids.contains(&id))).expect("removed");
    let unlisted = first(&events, |e| matches!(e, Event::PlayersRemoved(_))).expect("unlisted");
    assert!(told < gone && gone < unlisted, "{told} {gone} {unlisted}");
}

/// What a leaving guest rides leaves with it whole, the animals it carries included, and comes back
/// with it. Before: the animal of its boat stayed where the boat was, and was there twice at the
/// return; a boat under the animal the guest rode was not saved with it.
#[test]
fn the_animals_of_a_guests_boat_leave_and_return_with_it() {
    // The guest in the boat beside a pig; the guest on the pig in the boat.
    for (tag, on_the_pig) in [("m10-boat-pig", false), ("m10-pig-boat", true)] {
        let (mut t, g) = with_guests(tag, &[NEAR]);
        assert!(command(&mut t, "summon minecraft:oak_boat 4 ~ 4 {Passengers:[{id:\"minecraft:pig\",NoAI:1b}]}").0);
        let on = if on_the_pig { "pig" } else { "oak_boat" };
        assert!(command(&mut t, &format!("ride Guest0 mount @e[type=minecraft:{on},limit=1]")).0);
        let living = |t: &T| {
            let boats = t.s.carts.list.iter().flatten().filter(|c| !c.removed).count();
            let pigs = t.s.mobs.list.iter().filter(|m| !m.removed && m.kind == crate::mobs::species::Kind::Pig).count();
            (boats, pigs)
        };
        assert_eq!(living(&t), (1, 1), "setup");
        drop(g);
        t.s.lan_leave(0);
        assert_eq!(living(&t), (0, 0), "{on}: all of it left");
        t.s.game_tick();
        let _g = join(&mut t, "Guest0", 2);
        assert_eq!(living(&t), (1, 1), "{on}: back, once");
        let direct = t.s.as_guest(0, |s| s.player_vehicle_id().expect("riding again"));
        assert_eq!(t.s.mob_ref(direct).is_some(), on_the_pig, "{on}");
        let boat = t.s.carts.list.iter().flatten().find(|c| !c.removed).unwrap();
        assert_eq!(boat.passengers.len(), if on_the_pig { 1 } else { 2 }, "{on}");
    }
}

// ---- middle click ---------------------------------------------------------------------------

/// Middle click on an entity: an empty frame gives the frame under its name, and an operator in
/// creative holding Ctrl reads the profile of a player or a mannequin. Before: the frame lost its
/// name and Ctrl was ignored.
#[test]
fn middle_click_on_a_named_frame_and_on_a_player() {
    let (mut t, _g) = with_guests("m10-pick", &[[2.5, NEAR[1], 0.5]]);
    let guest = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap().player_id;
    (t.s.loaded, t.s.game_mode, t.s.cmd.op) = (true, 1, 4);
    let summon = |t: &mut T, what: &str| {
        assert!(command(t, &format!("summon {what}")).0, "{what}");
        let kind = what.split(' ').next().unwrap();
        let e = t.s.all_ents().into_iter().find(|e| t.s.ent_type(*e) == kind).unwrap();
        t.s.ent_id(e)
    };
    let frame = summon(&mut t, "minecraft:item_frame ~1 ~1 ~ {Facing:1b,Fixed:1b,CustomName:\"A\"}");
    let mannequin = summon(&mut t, "minecraft:mannequin ~ ~ ~2 {profile:\"Somebody\"}");
    let pick = |t: &mut T, id: i32, ctrl: bool| {
        let held = 36 + t.s.held as usize;
        t.s.slots[held] = None;
        let mut packet = Vec::new();
        rc_proto::varint::write_varint(&mut packet, id);
        packet.push(u8::from(ctrl));
        drain(t);
        let packet_id = ids(t).pick_item_from_entity;
        assert!(t.s.solo_packet(packet_id, &mut rc_proto::Reader::new(&packet)));
        let profile = first(&drain(t), |e| says(e, "commands.fetchprofile.entity.success")).is_some();
        (t.s.slots[36 + t.s.held as usize].clone(), profile)
    };
    let (item, _) = pick(&mut t, frame, false);
    let item = item.expect("frame");
    assert_eq!(item.id, "minecraft:item_frame");
    assert!(crate::items::component(&item, "minecraft:custom_name").is_some(), "name lost");
    for id in [mannequin, guest] {
        assert_eq!(pick(&mut t, id, true), (None, true));
        assert_eq!(pick(&mut t, id, false), (None, false), "without Ctrl");
        t.s.cmd.op = 0;
        assert_eq!(pick(&mut t, id, true), (None, false), "without the rights");
        (t.s.cmd.op, t.s.game_mode) = (4, 0);
        assert_eq!(pick(&mut t, id, true), (None, false), "in survival");
        t.s.game_mode = 1;
    }
    let (_, profile) = pick(&mut t, frame, true);
    assert!(!profile, "a frame has none");
}

// ---- players pushed by a piston -------------------------------------------------------------

/// A piston facing east at x = 2 on the row of z = 3, powered, whose head sweeps the cell x = 3.
fn powered_piston(t: &mut T) {
    // Its chunk ticks once those around it are there.
    let around: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
    t.s.load_now(&around);
    let y = FLOOR + 1;
    assert!(command(t, &format!("setblock 2 {y} 3 minecraft:piston[facing=east]")).0);
    assert!(command(t, &format!("setblock 1 {y} 3 minecraft:redstone_block")).0);
}

/// In the way of that head, then against it once it is out.
const IN_THE_WAY: [f64; 3] = [3.4, FLOOR as f64 + 1.0, 3.5];
const PUSHED_X: f64 = 4.31;

fn ticks(t: &mut T, n: usize) {
    for _ in 0..n {
        t.s.game_tick();
        t.s.tick += 1;
    }
}

/// A guest whose client says nothing is moved by the piston all the same, and presses the plate it
/// is pushed on; the old place, now behind the head, is refused. Before: the server left it where
/// it was and took the old place again.
#[test]
fn a_piston_moves_a_silent_guest() {
    let (mut t, _g) = with_guests("m10-piston-guest", &[IN_THE_WAY]);
    let y = FLOOR + 1;
    assert!(command(&mut t, &format!("setblock 4 {y} 3 minecraft:stone_pressure_plate")).0);
    powered_piston(&mut t);
    ticks(&mut t, 4);
    let guest = |t: &T| {
        let c = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap();
        (c.pos, c.last_good, c.teleport.is_some())
    };
    let (pos, last_good, sent_back) = guest(&t);
    assert!((pos[0] - PUSHED_X).abs() < 1.0e-6 && pos[1..] == IN_THE_WAY[1..], "{pos:?}");
    assert_eq!((last_good, sent_back), (pos, false), "nothing told to its client");
    assert!(command(&mut t, &format!("execute if block 4 {y} 3 minecraft:stone_pressure_plate[powered=true]")).0);
    t.s.as_guest(0, |s| s.on_move(Some(IN_THE_WAY), None, true, false));
    assert_eq!(guest(&t), (pos, pos, true), "the old place");
}

/// A lid that opens moves the players it sweeps too, by an ordinary movement: a guest in its way,
/// not one aboard a boat. Before: the server left them inside the lid.
#[test]
fn an_opening_lid_moves_a_guest() {
    let (mut t, _g) = with_guests("m10-lid", &[NEAR]);
    let [x, y, z] = NEAR;
    let area = rc_physics::Aabb { min: [x - 1.0, y, z - 1.0], max: [x + 1.0, y + 1.0, z + 1.0] };
    let place = |t: &T| {
        let c = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap();
        assert_eq!(c.pos, c.last_good);
        c.pos
    };
    t.s.shulker_shove(None, &area, [0.0, 0.0, 0.7]);
    let pushed = place(&t);
    assert!((pushed[2] - (z + 0.7)).abs() < 1.0e-9, "{pushed:?}");
    assert!(command(&mut t, &format!("summon minecraft:oak_boat {x} {y} {z}")).0);
    assert!(command(&mut t, "ride Guest0 mount @e[type=minecraft:oak_boat,limit=1]").0);
    let aboard = place(&t);
    t.s.shove_players(&area, [0.0, 0.0, 0.7]);
    assert_eq!(place(&t), aboard, "its boat takes it along");
}

/// The host is pushed at most 0.51 block per tick, and its client, which replays the piston, is
/// never sent back while it keeps up; a spectator stays where it is.
#[test]
fn a_piston_moves_the_host_as_its_client_does() {
    let start = |tag: &str| {
        let mut t = open(tag);
        (t.s.pos, t.s.last_good, t.s.loaded, t.s.teleport) = (IN_THE_WAY, IN_THE_WAY, true, None);
        t
    };
    let mut t = start("m10-piston-host");
    powered_piston(&mut t);
    let mut places = vec![t.s.pos[0]];
    for _ in 0..4 {
        ticks(&mut t, 1);
        // What its client says after its own replay.
        t.s.on_move(Some(t.s.pos), None, true, false);
        assert!(t.s.teleport.is_none(), "sent back at {:?}", t.s.pos);
        places.push(t.s.pos[0]);
    }
    assert!((places[4] - PUSHED_X).abs() < 1.0e-6, "{places:?}");
    assert!(places.windows(2).all(|p| (0.0..=0.51 + 1.0e-9).contains(&(p[1] - p[0]))), "{places:?}");

    let mut t = start("m10-piston-spectator");
    t.s.game_mode = 3;
    powered_piston(&mut t);
    ticks(&mut t, 4);
    assert_eq!(t.s.pos, IN_THE_WAY, "spectator");
}
