//! Layout and input of the panels over the other players and the friends, with invented accounts.

use rc_client::friends::FriendList;

use super::*;

const NONE: ModifiersState = ModifiersState::empty();

/// Interface of the installed game; `None` (test skipped) without a game or a GPU.
fn interface() -> Option<(Gui, wgpu::Queue)> {
    let e = crate::gui::tests_opt::env()?;
    let mut gui = crate::gui::tests_opt::gui(&e, crate::gui::tests_opt::ALL);
    gui.begin(1280, 720);
    Some((gui, e.queue))
}

fn player(uuid: u128, name: &str) -> Player {
    Player { uuid, name: name.into() }
}

fn friend(uuid: u128, name: &str) -> Friend {
    Friend { uuid, name: name.into() }
}

fn with_players(players: &[(u128, &str)]) -> World {
    let mut w = World { local: 1, local_name: "Me".into(), ..Default::default() };
    w.set_players(players.iter().map(|p| player(p.0, p.1)).collect());
    w.social_opened();
    w
}

fn with_friends(friends: FriendList) -> World {
    World { friends_state: State::Read, friends, requests_allowed: true, ..with_players(&[(8, "Bob")]) }
}

fn panel((widgets, list): (Vec<Widget>, Option<List>)) -> Panel {
    let mut p = Panel::new(widgets);
    p.list = list;
    p
}

fn of(p: &Panel, id: u32) -> &Widget {
    p.get(id).unwrap_or_else(|| panic!("component {id}"))
}

fn place(w: &Widget) -> [i32; 4] {
    [w.x, w.y, w.w, w.h]
}

fn label(w: &Widget) -> String {
    crate::widgets::text_of(&w.msg)
}

/// Text of the list, on one line.
fn text(w: &World) -> String {
    w.text.iter().map(|l| crate::widgets::text_of(l).trim().to_owned()).collect::<Vec<_>>().join(" ")
}

/// Panel of 220 in the middle, tabs above it, rows of 29 after 3 pixels, bar against the rows.
#[test]
fn players_layout() {
    let Some((gui, _)) = interface() else { return };
    let mut w = with_players(&[(7, "Amy"), (8, "Bob"), (1, "Me")]);
    let p = panel(build_players(&gui, &mut w, "", 640, 360));
    let tabs = [0, 1, 2].map(|i| place(of(&p, TAB + i)));
    assert_eq!(tabs, [[210, 19, 74, 20], [284, 19, 73, 20], [357, 19, 73, 20]]);
    assert_eq!(label(of(&p, TAB)), tr(&gui.lang, "gui.player_interactions.tab_all", &["2".into()]));
    assert_eq!([place(of(&p, SORT)), place(of(&p, SEARCH))], [[216, 52, 20, 20], [239, 52, 185, 20]]);
    assert_eq!([place(of(&p, PROFILE)), place(of(&p, PROFILE + 1))], [[217, 5, 24, 24], [217, 34, 24, 24]]);
    assert!(p.get(PROFILE + 2).is_none(), "the local player is not listed");
    let l = p.list.as_ref().expect("list");
    assert_eq!((l.x, l.y, l.w, l.h, l.bar_gap, l.content), (210, 79, 220, 263, 0, 3 + 2 * 29));
}

/// Every row in view asks for the head of its player, at its place, a slot of its own each.
#[test]
fn players_show_their_heads() {
    let Some((mut gui, queue)) = interface() else { return };
    let mut w = with_players(&[(7, "Amy"), (8, "Bob")]);
    let p = panel(build_players(&gui, &mut w, "", 640, 360));
    let mut drawn = Vec::new();
    let look = (Look::of(&p, None), 0.0);
    let list = p.list.as_ref().expect("list");
    draw_rows(Id::Social, &mut gui, &queue, &w, list, look, &mut |_, _, row, at| drawn.push((row, at)));
    assert_eq!(drawn, [((0, 7), (217, 84)), ((1, 8), (217, 113))]);
}

/// Text of a page without anyone; the blocked one has a link, a search says that nobody was found.
#[test]
fn empty_pages_of_players() {
    let Some((gui, _)) = interface() else { return };
    let mut w = with_players(&[]);
    let shown = |w: &mut World, search: &str| {
        w.choose_again();
        let p = panel(build_players(&gui, w, search, 640, 360));
        let (b, l) = (of(&p, TEXT), p.list.as_ref().expect("list"));
        assert_eq!((b.x, b.w, b.h), (216, 208, 9 * w.text.len() as i32 + 8));
        assert_eq!(b.y, (l.h - b.h) / 2, "in the middle");
        text(w)
    };
    assert_eq!(shown(&mut w, ""), t(&gui, "gui.player_interactions.empty"));
    w.social_page = 2;
    let link = t(&gui, "gui.player_interactions.empty_blocked.link");
    let blocked = tr(&gui.lang, "gui.player_interactions.empty_blocked", &[link]).replace('\n', " ");
    assert_eq!(shown(&mut w, ""), blocked);
    assert!(w.text.iter().flatten().any(|c| c.style.underlined), "link");
    w.social_page = 0;
    w.set_players(vec![player(7, "Amy")]);
    assert_eq!(shown(&mut w, "zz"), t(&gui, "gui.player_interactions.search.no_results"));
    assert!(!w.text.iter().flatten().any(|c| c.style.underlined), "no link");
}

/// Clicks that no component takes: beside the head a row gives the focus to its button, a link opens
/// and the text around it does not, outside the panel (8 pixels around its content) it closes.
#[test]
fn clicks_of_the_panels() {
    let Some((gui, _)) = interface() else { return };
    let (sw, sh) = (gui.width as i32, gui.height as i32);
    let x = (sw - 220) / 2;
    let mut w = with_players(&[(7, "Amy"), (8, "Bob")]);
    let mut p = panel(build_players(&gui, &mut w, "", sw, sh));
    let click = |w: &World, p: &mut Panel, x: i32, y: i32, button| {
        clicked(Id::Social, &gui, w, p, (x as f32 + 0.5, y as f32 + 0.5), button)
    };
    assert_eq!(click(&w, &mut p, x + 100, 79 + 3 + 29 + 10, 0), Some(Vec::new()));
    assert_eq!(p.focus.map(|i| p.widgets[i].id), Some(PROFILE + 1));
    assert_eq!(click(&w, &mut p, x + 10, 79 + 10, 0), None, "left to the button over the head");
    let close = Some(vec![Event::Press(CLOSE)]);
    assert_eq!(click(&w, &mut p, x - 9, 100, 0), close);
    assert_eq!(click(&w, &mut p, x - 8, 100, 0), None);
    assert_eq!([click(&w, &mut p, x + 227, 100, 0), click(&w, &mut p, x + 228, 100, 0)], [None, close.clone()]);
    assert_eq!([click(&w, &mut p, x, sh - 11, 0), click(&w, &mut p, x, sh - 10, 0)], [None, close]);
    assert_eq!(click(&w, &mut p, 2, 2, 1), None, "right button");
    // The link: a centred line of 208 whose underlined part alone answers.
    w.set_players(Vec::new());
    w.social_page = 2;
    w.choose_again();
    p = panel(build_players(&gui, &mut w, "", sw, sh));
    let (line, row) = w.text.iter().enumerate().find_map(|(i, l)| {
        l.iter().any(|c| c.style.underlined).then(|| (l.clone(), i as i32))
    }).expect("link");
    let from = line.iter().position(|c| c.style.underlined).expect("link");
    let left = x + 110 - rc_text::width(&gui, &line) / 2 + rc_text::width(&gui, &line[..from]);
    let top = p.list.as_ref().expect("list").screen_y(of(&p, TEXT).y) + 4;
    assert_eq!(click(&w, &mut p, left + 2, top + 9 * row + 3, 0), Some(vec![Event::Press(LINK)]));
    assert_eq!(click(&w, &mut p, x + 8, top - 2, 0), Some(Vec::new()), "beside the link");
    assert_eq!(p.focus.map(|i| p.widgets[i].id), Some(TEXT));
    let mut out = Vec::new();
    let step = handle(Id::Social, &Event::Press(LINK), &gui, &mut w, "", &mut out);
    assert!(matches!(step, Step::Open(Id::Confirm(Confirm::Link))));
    assert_eq!(w.url, "https://aka.ms/javablocking");
}

/// Tab only stops on the tab shown; an arrow, Ctrl+Tab and Ctrl+digit show another one.
#[test]
fn keys_of_the_tabs() {
    let Some((gui, _)) = interface() else { return };
    let mut w = with_players(&[(7, "Amy")]);
    w.social_page = 1;
    let mut p = panel(build_players(&gui, &mut w, "", 640, 360));
    let focus = |p: &Panel| p.focus.map(|i| p.widgets[i].id);
    let mut out = Vec::new();
    key(Id::Social, &w, &mut p, KeyCode::Tab, NONE, &mut out);
    assert_eq!(focus(&p), Some(TAB + 1));
    key(Id::Social, &w, &mut p, KeyCode::Tab, NONE, &mut out);
    assert_eq!((focus(&p), out.len()), (Some(SORT), 0));
    key(Id::Social, &w, &mut p, KeyCode::Tab, ModifiersState::SHIFT, &mut out);
    key(Id::Social, &w, &mut p, KeyCode::ArrowRight, NONE, &mut out);
    assert_eq!((focus(&p), &*out), (Some(TAB + 2), &[Event::Press(TAB + 2)][..]));
    assert!(p.widgets.iter().filter(|x| x.id < SORT && x.id >= TAB).all(|x| x.active));
    let mut ctrl = |k, mods| ctrl_tab(Id::Social, &w, &mut p, k, mods);
    let press = |i| Some(Event::Press(TAB + i));
    assert_eq!(ctrl(KeyCode::Tab, ModifiersState::CONTROL), press(2));
    assert_eq!(ctrl(KeyCode::Tab, ModifiersState::CONTROL | ModifiersState::SHIFT), press(0));
    assert_eq!(ctrl(KeyCode::Digit1, ModifiersState::CONTROL), press(0));
    assert_eq!(ctrl(KeyCode::Digit9, ModifiersState::CONTROL), press(2), "the last one");
    assert_eq!(ctrl(KeyCode::KeyA, ModifiersState::CONTROL), None);
    assert_eq!(ctrl(KeyCode::Tab, NONE), None);
}

/// Friends by presence then by name, searched by name; the list being read, then each failure.
#[test]
fn friends_page_shows_the_list_read() {
    let Some((gui, _)) = interface() else { return };
    let list = FriendList { friends: vec![friend(9, "Cleo"), friend(8, "Bob"), friend(10, "amos")], ..Default::default() };
    let mut w = with_friends(list);
    let names = |w: &World| w.lines.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    let p = panel(build_friends(&gui, &mut w, "", 640, 360));
    assert_eq!(names(&w), ["Bob", "amos", "Cleo"], "Bob plays here");
    assert_eq!([0, 1].map(|i| place(of(&p, TAB + i))), [[210, 19, 110, 20], [320, 19, 110, 20]]);
    assert_eq!(place(of(&p, NAME))[..2], [247, 54]);
    assert_eq!([place(of(&p, SORT)), place(of(&p, SEARCH))], [[216, 85, 20, 20], [240, 85, 160, 20]]);
    assert_eq!(p.list.as_ref().map(|l| (l.y, l.h)), Some((109, 233)));
    assert_eq!(place(of(&p, PROFILE))[..2], [217, 2]);
    assert!(text(&w).contains(&t(&gui, "gui.friends.empty_state.link")), "footer: {}", text(&w));
    w.sort = Sort::Name;
    build_friends(&gui, &mut w, "", 640, 360);
    assert_eq!(names(&w), ["amos", "Bob", "Cleo"]);
    build_friends(&gui, &mut w, " O", 640, 360);
    assert_eq!((names(&w), w.text.len()), (vec!["amos".to_owned(), "Bob".into(), "Cleo".into()], 0));
    build_friends(&gui, &mut w, "cl", 640, 360);
    assert_eq!(names(&w), ["Cleo"]);
    build_friends(&gui, &mut w, "zz", 640, 360);
    assert_eq!((names(&w).len(), text(&w)), (0, t(&gui, "gui.friends.search.no_results")));
    w.friends = FriendList::default();
    build_friends(&gui, &mut w, "", 640, 360);
    let link = t(&gui, "gui.friends.empty_state.link");
    assert_eq!(text(&w), tr(&gui.lang, "gui.friends.empty_state", &[link]).replace('\n', " "));
    w.friends_state = State::Loading;
    let p = panel(build_friends(&gui, &mut w, "", 640, 360));
    assert!(w.text.is_empty() && !of(&p, SEARCH).active, "being read");
    for (state, key) in [
        (State::Unavailable, "temporary_unavailable"),
        (State::NoProfile, "user_may_lack_active_profile"),
        (State::Unauthorized, "unauthorized"),
        (State::Failed, "generic"),
    ] {
        w.friends_state = state;
        build_friends(&gui, &mut w, "", 640, 360);
        assert_eq!(text(&w), t(&gui, &format!("gui.friends.error.{key}")).replace('\n', " "));
    }
}

/// Requests: received then sent under their titles, a search from 15 of them, the reason of an empty
/// page.
#[test]
fn requests_page_shows_both_ways() {
    let Some((gui, _)) = interface() else { return };
    let list = FriendList { incoming: vec![friend(9, "Cleo")], outgoing: vec![friend(10, "Amos")], ..Default::default() };
    let mut w = with_friends(list);
    w.friends_page = 1;
    let p = panel(build_friends(&gui, &mut w, "", 640, 360));
    assert_eq!(w.lines.iter().map(|l| (l.top, l.uuid)).collect::<Vec<_>>(), [(17, 9), (17 + 29 + 17, 10)]);
    let xs: Vec<i32> = p.widgets.iter().filter(|w| w.id == INERT).map(|w| w.x).collect();
    assert_eq!(xs, [380, 404, 404], "accept, decline, withdraw");
    assert!(p.get(SEARCH).is_none());
    assert_eq!(label(of(&p, TAB + 1)), tr(&gui.lang, "gui.friends.requests_count", &["1".into()]));
    w.friends.outgoing = (0..14).map(|i| friend(20 + i, "Amos")).collect();
    let p = panel(build_friends(&gui, &mut w, "cle", 640, 360));
    assert_eq!((p.get(SEARCH).map(place), w.lines.len()), (Some([216, 52, 208, 20]), 1));
    let shown = |w: &mut World| {
        build_friends(&gui, w, "", 640, 360);
        text(w)
    };
    w.friends = FriendList::default();
    assert_eq!(shown(&mut w), t(&gui, "gui.friends.pending.empty"));
    w.requests_allowed = false;
    assert_eq!(shown(&mut w), t(&gui, "gui.friends.pending.disabled").replace('\n', " "));
}

/// Options of a player: places, texts by what it is to the account, and the mute button.
#[test]
fn options_of_a_player() {
    let Some((gui, _)) = interface() else { return };
    // Identifier of this test only: the muted players are shared by the whole process.
    let uuid = 0x4d34_3100_0000_4000_8000_0000_0000_0010;
    let mut w = with_friends(FriendList::default());
    w.profile = player(uuid, "Cleo");
    let labels = |w: &World| {
        let p = panel(build_options(&gui, w, 640, 360));
        p.widgets.iter().filter(|w| w.id == INERT).map(label).collect::<Vec<_>>()
    };
    let p = panel(build_options(&gui, &w, 640, 360));
    assert_eq!(place(of(&p, NAME))[..2], [311, 118]);
    assert_eq!([place(of(&p, MUTE)), place(of(&p, DONE))], [[280, 187, 200, 20], [220, 334, 200, 20]]);
    let places: Vec<_> = p.widgets.iter().filter(|w| w.id == INERT).map(place).collect();
    assert_eq!(places, [[280, 161, 200, 20], [280, 213, 200, 20]]);
    let report = t(&gui, "gui.player_options.report");
    let one = |key: &str| vec![t(&gui, key), report.clone()];
    assert_eq!(labels(&w), one("gui.player_options.send_request"));
    w.friends.outgoing = vec![friend(uuid, "Cleo")];
    assert_eq!(labels(&w), one("gui.player_options.cancel_request"));
    w.friends = FriendList { friends: vec![friend(uuid, "Cleo")], ..Default::default() };
    assert_eq!(labels(&w), one("gui.player_options.unfriend"));
    w.friends = FriendList { incoming: vec![friend(uuid, "Cleo")], ..Default::default() };
    assert_eq!(labels(&w), [t(&gui, "gui.friends.accept"), t(&gui, "gui.friends.decline"), report.clone()]);
    // Muted, then heard again.
    let mut seen = Vec::new();
    for _ in 0..2 {
        let mut out = Vec::new();
        let step = handle(Id::PlayerOptions, &Event::Press(MUTE), &gui, &mut w, "", &mut out);
        assert!(matches!(step, Step::Rebuild));
        assert!(matches!(&*out, [Action::HidePlayer(_, name)] if name == "Cleo"));
        seen.push((rc_client::chat::is_hidden(uuid), label(of(&panel(build_options(&gui, &w, 640, 360)), MUTE))));
    }
    let of = |key: &str| t(&gui, key);
    assert_eq!(seen, [(true, of("gui.player_options.unmute")), (false, of("gui.player_options.mute"))]);
}

/// The account is only read: whatever the page, no button that would change it can be pressed.
#[test]
fn nothing_writes_to_the_account() {
    let Some((gui, _)) = interface() else { return };
    let all = FriendList {
        friends: vec![friend(9, "Cleo")],
        incoming: vec![friend(10, "Amos")],
        outgoing: vec![friend(11, "Dora")],
    };
    let mut w = with_friends(all);
    let mut inert = 0;
    let mut check = |(widgets, _): (Vec<Widget>, Option<List>)| {
        for b in widgets.iter().filter(|w| w.id == INERT) {
            assert!(!b.active, "{}", label(b));
            inert += 1;
        }
    };
    for page in 0..2 {
        w.friends_page = page;
        check(build_friends(&gui, &mut w, "", 640, 360));
    }
    for uuid in 9..12 {
        w.profile = player(uuid, "x");
        check(build_options(&gui, &w, 640, 360));
    }
    assert_eq!(inert, 2 + 3 + 2 + 3 + 2);
}

/// Friends opened from the pause menu with the keyboard: the mouse cursor is back as soon as the mouse
/// is used in the panel, whatever the menu below was last given. Its key closes it, not while a text
/// is typed.
#[test]
fn friends_over_the_pause_menu() {
    use crate::menus::Menus;
    use crate::widgets::{Cursor, take_cursor};
    let Some((mut gui, queue)) = interface() else { return };
    let mut o = Options::default();
    let mut menus = Menus::new(Vec::new());
    menus.open(Id::Pause, true);
    let cursor = |menus: &mut Menus, gui: &mut Gui, o: &Options| {
        take_cursor();
        menus.draw(gui, &queue, o, Some((320.0, 5.0)), 0.0, &mut |_, _, _, _| {});
        take_cursor()
    };
    assert_eq!(cursor(&mut menus, &mut gui, &o), Cursor::Hidden, "pause menu, opened with the keyboard");
    menus.open(Id::Friends, true);
    assert_eq!(cursor(&mut menus, &mut gui, &o), Cursor::Hidden, "and so is the panel");
    menus.motion(&gui, &mut o, (300.0, 5.0));
    menus.motion(&gui, &mut o, (320.0, 5.0));
    assert_eq!(cursor(&mut menus, &mut gui, &o), Cursor::Arrow, "the mouse is back");
    assert!(menus.friends_key(&mut o).is_some());
    assert_eq!(menus.top(), Some(Id::Pause));
    assert!(menus.friends_key(&mut o).is_some());
    assert_eq!(menus.top(), Some(Id::Friends));
    menus.open(Id::Options, false);
    assert!(menus.friends_key(&mut o).is_none(), "another screen");
}
