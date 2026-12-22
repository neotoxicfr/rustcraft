//! Social interactions (rows that stay in place, their layout) and world options in demo mode. Each
//! test fails on the code before it.

use super::*;

fn player(uuid: u128, name: &str) -> Player {
    Player { uuid, name: name.into() }
}

/// Interface of the installed game; `None` (test skipped) without a game or a GPU.
fn interface() -> Option<Gui> {
    interface_with_queue().map(|(gui, _)| gui)
}

fn interface_with_queue() -> Option<(Gui, wgpu::Queue)> {
    let e = crate::gui::tests_opt::env()?;
    let mut gui = crate::gui::tests_opt::gui(&e, crate::gui::tests_opt::ALL);
    gui.begin(1280, 720);
    Some((gui, e.queue))
}

/// A row: background 2 pixels inside, head of 24, name centred, or above the status.
#[test]
fn social_row_layout() {
    let plain = social_row(100, 50, false);
    assert_eq!(plain.back, [102, 52, 318, 84]);
    assert_eq!((plain.head, plain.text_x, plain.name_y, plain.status_y), ((106, 56), 134, 63, None));
    let status = social_row(100, 50, true);
    assert_eq!((status.name_y, status.status_y), (59, Some(71)));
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
    build_social(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, bob, zoe]);
    // Bob leaves, Cat arrives.
    w.set_players(vec![player(amy, "Amy"), player(zoe, "Zoe"), player(cat, "Cat")]);
    build_social(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, bob, zoe, cat]);
    // Bob is back: same row.
    w.set_players(vec![player(amy, "Amy"), player(bob, "Bob"), player(zoe, "Zoe"), player(cat, "Cat")]);
    build_social(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, bob, zoe, cat]);
    // A search sorts again; someone it refuses does not appear.
    build_social(&gui, &mut w, "A", 640, 360);
    assert_eq!(w.shown, [amy, cat]);
    w.set_players(vec![player(amy, "Amy"), player(ID + 5, "Dan"), player(ID + 6, "Eve")]);
    build_social(&gui, &mut w, "a", 640, 360);
    assert_eq!(w.shown, [amy, cat, ID + 5], "Eve refused; same search whatever the case");
    // Tab of the hidden players: only an arrival who is hidden is added, and one shown again stays.
    rc_client::chat::set_hidden(amy, true);
    w.social_page = 1;
    build_social(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy]);
    rc_client::chat::set_hidden(zoe, true);
    w.set_players(vec![player(amy, "Amy"), player(zoe, "Zoe"), player(ID + 7, "Fay")]);
    rc_client::chat::set_hidden(amy, false);
    build_social(&gui, &mut w, "", 640, 360);
    assert_eq!(w.shown, [amy, zoe]);
    rc_client::chat::set_hidden(zoe, false);
    // Opened again: first tab, chosen anew.
    w.social_opened();
    build_social(&gui, &mut w, "", 640, 360);
    assert_eq!((w.social_page, w.shown.first()), (0, Some(&amy)));
}

/// Buttons of a row: 4 pixels from the background's edge and from each other, tooltip after half a
/// second.
#[test]
fn social_row_buttons() {
    let Some(gui) = interface() else { return };
    let mut w = World { local: 1, ..Default::default() };
    w.set_players(vec![player(7, "Amy")]);
    w.social_opened();
    let (widgets, list) = build_social(&gui, &mut w, "", 640, 360);
    let list = list.expect("list");
    let right = list.row_left() + 220;
    let of = |id| widgets.iter().find(|w| w.id == id).expect("button");
    for (id, x) in [(S_HIDE, right - 50), (S_REPORT, right - 26)] {
        let b = of(id);
        assert_eq!((b.x, b.y, b.w, b.h, b.tooltip_delay), (x, 10, 20, 20, 0.5));
    }
    assert_eq!(list.clip_top, 4);
}

/// Every row in view asks for the head of its player, at its place.
#[test]
fn social_rows_show_the_heads() {
    let Some((mut gui, queue)) = interface_with_queue() else { return };
    let mut w = World { local: 1, ..Default::default() };
    w.set_players(vec![player(7, "Amy"), player(8, "Bob")]);
    w.social_opened();
    let list = build_social(&gui, &mut w, "", 640, 360).1.expect("list");
    let mut drawn = Vec::new();
    draw_social_rows(&mut gui, &queue, &w, &list, &mut |_, _, row, at| drawn.push((row, at)));
    let (x, y) = (list.row_left() + 6, list.y + 2 + 6);
    assert_eq!(drawn, [((0, 7), (x, y)), ((1, 8), (x, y + 36))]);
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
