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
    assert_eq!(pass(&mut t), 0, "before its first tick");
    t.s.tick += 1;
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
    t.s.waypoints_tick();
    let place = |t: &T| WaypointPos::Block(crate::mobs::mth::block_of(t.s.pos));
    assert_eq!(about(&guest_waypoints(&t, &g[0].from), host), [(WaypointOp::Track, place(&t))], "at once for the respawned");
    assert!(about(&host_waypoints(&t), guest).is_empty(), "new entity, not ticked yet");
    t.s.tick += 1;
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
    (read_by_guest(&g[0]), read_by_host(&t));
    assert!(command(&mut t, "version").0);
    let lines = read_by_host(&t);
    assert!(lines > 0 && read_by_guest(&g[0]) == 0, "setup: the host reads its own answer");
    assert!(command(&mut t, "execute as Guest0 run version").0);
    assert_eq!((read_by_guest(&g[0]), read_by_host(&t)), (lines, 0));
}
