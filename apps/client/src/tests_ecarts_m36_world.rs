//! Other players (rows that stay in place) and world options in demo mode. Each
//! test fails on the code before it.

use super::*;

fn player(uuid: u128, name: &str) -> Player {
    Player { uuid, name: name.into() }
}

/// Interface of the installed game; `None` (test skipped) without a game or a GPU.
fn interface() -> Option<Gui> {
    let e = crate::gui::tests_opt::env()?;
    let mut gui = crate::gui::tests_opt::gui(&e, crate::gui::tests_opt::ALL);
    gui.begin(1280, 720);
    Some(gui)
}

/// While the screen is open its rows stay in place: whoever leaves is greyed where it was, whoever
/// arrives goes last, whoever comes back is online again; a search or a tab chooses them again.
#[test]
fn social_rows_stay_in_place() {
    // Identifiers of this test only: the hidden players are shared by the whole process.
    const ID: u128 = 0x4d33_3600_0000_4000_8000_0000_0000_0000;
    let (amy, bob, zoe, cat) = (ID + 1, ID + 2, ID + 3, ID + 4);
    let Some(gui) = interface() else { return };
    let mut w = World { local: 1, ..Default::default() };
    w.set_players(vec![player(amy, "Amy"), player(bob, "Bob"), player(zoe, "Zoe")]);
    w.social_opened();
    social::build_players(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, bob, zoe]);
    // Bob leaves, Cat arrives.
    w.set_players(vec![player(amy, "Amy"), player(zoe, "Zoe"), player(cat, "Cat")]);
    social::build_players(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, bob, zoe, cat]);
    // Bob is back: same row.
    w.set_players(vec![player(amy, "Amy"), player(bob, "Bob"), player(zoe, "Zoe"), player(cat, "Cat")]);
    social::build_players(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, bob, zoe, cat]);
    // A search sorts again; someone it refuses does not appear.
    social::build_players(&gui, &mut w, "A", 640, 360);
    assert_eq!(w.shown, [amy, cat]);
    w.set_players(vec![player(amy, "Amy"), player(ID + 5, "Dan"), player(ID + 6, "Eve")]);
    social::build_players(&gui, &mut w, "a", 640, 360);
    assert_eq!(w.shown, [amy, cat, ID + 5], "Eve refused; same search whatever the case");
    // Tab of the hidden players: only an arrival who is hidden is added, and one shown again stays.
    rc_client::chat::set_hidden(amy, true);
    w.social_page = 1;
    social::build_players(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy]);
    rc_client::chat::set_hidden(zoe, true);
    w.set_players(vec![player(amy, "Amy"), player(zoe, "Zoe"), player(ID + 7, "Fay")]);
    rc_client::chat::set_hidden(amy, false);
    social::build_players(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, zoe]);
    rc_client::chat::set_hidden(zoe, false);
    // Opened again: first tab, chosen anew.
    w.social_opened();
    social::build_players(&gui, &mut w, "", 640, 360);
    assert_eq!((w.social_page, w.shown.first()), (0, Some(&amy)));
}

/// Commands of the world options: refused in demo mode first, then in hardcore to a host who does not
/// have them; a host who has them can turn them off.
#[test]
fn commands_button_in_demo_and_hardcore() {
    let Some(gui) = interface() else { return };
    let tip = |key: &str| {
        let mut b = Widget::button(0, 0, 0, 0, "");
        b.set_tooltip(&gui, &t(&gui, key));
        b.tooltip.concat().iter().map(|s| s.c).collect::<String>()
    };
    for (demo, hardcore, op_level, active, key) in [
        (true, true, 4, false, "options.worldOptions.allow_commands.disabled.demo.tooltip"),
        (true, false, 4, false, "options.worldOptions.allow_commands.disabled.demo.tooltip"),
        (false, true, 0, false, "options.worldOptions.allow_commands.disabled.tooltip"),
        (false, true, 4, true, "options.worldOptions.allow_commands.tooltip"),
        (false, false, 0, true, "options.worldOptions.allow_commands.tooltip"),
    ] {
        let ctx = Ctx { solo: true, demo, hardcore, op_level, ..Default::default() };
        let mut w = World { ctx, ..Default::default() };
        w.start_world_options();
        let (widgets, _) = build_world_options(&gui, &w, 640, 360);
        let b = widgets.iter().find(|w| w.id == W_COMMANDS).expect("button");
        let shown: String = b.tooltip.concat().iter().map(|s| s.c).collect();
        assert_eq!((b.active, shown), (active, tip(key)), "demo {demo}, hardcore {hardcore}, level {op_level}");
    }
}

/// Restrictions: an account that only reads its friends is told so in yellow, unless something else
/// already refuses the messages of the players; the privacy settings stand beside "Done".
#[test]
fn restrictions_of_a_friends_only_account() {
    let Some(gui) = interface() else { return };
    let mut o = Options::default();
    let messages = |o: &Options, friends_only| {
        let (widgets, _) = build_restrictions(&gui, o, (true, friends_only), 640, 360);
        let line = widgets.iter().rev().find(|w| matches!(w.kind, Kind::Label { .. })).expect("last line");
        let color = line.msg.first().and_then(|c| c.style.color);
        let button = |id| widgets.iter().find(|w| w.id == id).map(|w| (w.x, w.y, w.w)).expect("button");
        assert_eq!([button(R_PRIVACY), button(DONE)], [(166, 334, 150), (324, 334, 150)]);
        (crate::widgets::text_of(&line.msg), color)
    };
    let expected = |state: &str, color| {
        (t(&gui, &format!("restrictions_screen.permission.receive_player_messages.{state}")), Some(color))
    };
    assert_eq!(messages(&o, false), expected("allowed", 0x55_ff55));
    assert_eq!(messages(&o, true), expected("friends_only", 0xff_ff55));
    o.set("chatVisibility", Val::I(1));
    assert_eq!(messages(&o, true), expected("denied", 0xff_5555));
}
