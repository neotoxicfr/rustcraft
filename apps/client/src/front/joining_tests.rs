//! Screens on the way into a server: where a transfer goes back to, how long the loading screen
//! waits, and the name of the session in the window title.

use std::time::Duration;

use super::*;

/// Transfer asked for in a world, or while one loads or is configured: the connection screen of the
/// new attempt has the server list under it, which "Cancel" goes back to. The old code kept the
/// screens of the world left: with none the panorama stayed alone without a button, and the
/// loading screen of the world left came back.
#[test]
fn a_cancelled_transfer_returns_to_the_server_list() {
    let o = Options::default();
    let stacks: [Vec<Screen>; 3] =
        [Vec::new(), vec![Screen::Loading(Loading::new(LoadReason::Other))], vec![Screen::Reconfig(Box::default())]];
    for (case, stack) in stacks.into_iter().enumerate() {
        let mut f = Front::new(Vec::new(), "x".into());
        f.stack = stack;
        f.close_connecting();
        f.ensure_parent(&o);
        f.open_connecting();
        assert!(f.is_connecting(), "case {case}");
        f.close_connecting();
        assert!(matches!(f.stack.as_slice(), [Screen::Title(_), Screen::Multiplayer(_)]), "case {case}");
    }
}

/// Transfer during the first login or configuration: the screen the connection was started from is
/// still there (the direct connection's, say), and stays.
#[test]
fn a_transfer_before_the_world_keeps_the_screen_it_started_from() {
    let o = Options::default();
    let mut f = Front::new(Vec::new(), "x".into());
    f.open_title(&o, false);
    f.open_connecting();
    f.close_connecting();
    f.ensure_parent(&o);
    assert!(matches!(f.stack.as_slice(), [Screen::Title(_)]));
}

/// The server has not said the chunks are on their way (event 13): the loading screen stays,
/// however long it takes. Once it has, the 30 s count from the opening of the screen, and the
/// delay of a new world runs after them. The old code closed the screen on nothing after 30 s.
#[test]
fn the_loading_screen_waits_for_the_server_however_long() {
    let mut f = Front::new(Vec::new(), "x".into());
    f.close_delay = Duration::from_millis(500);
    f.enter_world();
    let Some(Screen::Loading(l)) = f.stack.last() else { panic!("no loading screen") };
    let since = l.since;
    let at = |ms| since + Duration::from_millis(ms);
    assert!(!f.loading_done_at(false, at(31_000)));
    assert!(!f.loading_done_at(true, at(120_000)), "camera above the world, chunks not announced");
    f.chunks_started();
    assert!(!f.loading_done_at(false, at(120_001)), "the delay starts now");
    assert!(!f.loading_done_at(false, at(120_500)));
    assert!(f.loading_done_at(false, at(120_501)));
    // Chunks announced at once, the player's one never ready.
    f.close_delay = Duration::from_millis(500);
    f.enter_world();
    f.chunks_started();
    let Some(Screen::Loading(l)) = f.stack.last() else { panic!("no loading screen") };
    let since = l.since;
    let at = |ms| since + Duration::from_millis(ms);
    assert!(!f.loading_done_at(false, at(30_000)));
    assert!(!f.loading_done_at(false, at(30_001)));
    assert!(!f.loading_done_at(false, at(30_500)));
    assert!(f.loading_done_at(false, at(30_501)));
}

/// A world of the local network says so in the window title for the player who joined it too.
#[test]
fn the_window_title_names_a_joined_lan_world() {
    assert_eq!(title_mode_key(false, false, true), "title.multiplayer.lan");
    assert_eq!(title_mode_key(false, true, false), "title.multiplayer.other");
}

/// Connection lost while the server takes the session back to its configuration: the world was
/// already left, the notifications shown since stay. The old code cleared them with it.
#[test]
fn a_connection_lost_during_the_configuration_leaves_no_world() {
    let mut f = Front::new(Vec::new(), "x".into());
    assert!(!f.leaves_a_world(), "menus");
    f.enter_world();
    assert!(f.leaves_a_world());
    f.open_reconfig();
    assert!(!f.leaves_a_world());
    f.enter_world();
    assert!(f.leaves_a_world(), "next world");
}
