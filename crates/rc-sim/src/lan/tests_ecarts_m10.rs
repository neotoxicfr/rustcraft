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
