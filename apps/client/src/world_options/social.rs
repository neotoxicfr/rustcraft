//! Panels of 220 over the screen they were opened from, "Other Players" and "Friends", and the options
//! of one player. The friends list is the one of the account, shown as the service gives it: sending,
//! answering, withdrawing a request, removing a friend and choosing one's visibility write to the
//! account, so their buttons are there but inactive (the project only reads it).

use rc_client::friends::{Friend, State};
use winit::keyboard::{KeyCode, ModifiersState};

use super::*;

const WIDTH: i32 = 220;
/// Rows of players: width, and distance from the edge of the panel.
const ROW: i32 = 208;
const MARGIN: i32 = 6;
const ROW_H: i32 = 29;
/// Requests from which their page has a search field.
const SEARCHED_REQUESTS: usize = 15;

const TAB: u32 = 230;
const SORT: u32 = 240;
const NAME: u32 = 241;
/// Text of an empty page or under the list, with or without a link.
const TEXT: u32 = 242;
const LINK: u32 = 243;
const CLOSE: u32 = 244;
const MUTE: u32 = 245;
/// Buttons that would write to the account or report a player.
const INERT: u32 = 246;
/// Player `i` displayed: opens the player options.
const PROFILE: u32 = 4000;

/// Order of the players: those online first, or the names alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Presence,
    Name,
}

/// Player drawn in the list.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Line {
    /// Top in the content of the list.
    pub top: i32,
    pub uuid: u128,
    pub name: String,
}

/// Focus and mouse the rows and the tabs are drawn with.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    focus: Option<u32>,
    keyboard: bool,
    mouse: Option<(f32, f32)>,
}

impl Look {
    pub(crate) fn of(panel: &Panel, mouse: Option<(f32, f32)>) -> Look {
        let focus = panel.focus.and_then(|i| panel.widgets.get(i)).map(|w| w.id);
        Look { focus, keyboard: panel.keyboard, mouse }
    }

    fn over(&self, (x, y, w, h): (i32, i32, i32, i32)) -> bool {
        self.mouse.is_some_and(|m| {
            (x as f32..(x + w) as f32).contains(&m.0) && (y as f32..(y + h) as f32).contains(&m.1)
        })
    }

    /// Highlighted by the last input used: the focus after the keyboard, else the mouse over it.
    fn lit(&self, id: u32, hovered: bool) -> bool {
        if self.keyboard { self.focus == Some(id) } else { hovered }
    }
}

/// Panel drawn over the screen that opened it.
pub(crate) fn is_overlay(id: Id) -> bool {
    matches!(id, Id::Social | Id::Friends)
}

fn left(sw: i32) -> i32 {
    (sw - WIDTH) / 2
}

/// Widths of the tabs.
fn tab_widths(id: Id) -> &'static [i32] {
    if id == Id::Friends { &[110, 110] } else { &[74, 73, 73] }
}

fn page(id: Id, w: &World) -> usize {
    usize::from(if id == Id::Friends { w.friends_page } else { w.social_page })
}

fn tabs(id: Id, x: i32, labels: &[String]) -> Vec<Widget> {
    let mut at = x;
    let tab = |(i, (&width, label)): (usize, (&i32, &String))| {
        let area = Kind::Area { sound: false, outline: false, extra: 0 };
        let w = Widget::new(TAB + i as u32, area, at, 19, width, 20, chars(label)).named(label.clone());
        at += width;
        w
    };
    tab_widths(id).iter().zip(labels).enumerate().map(tab).collect()
}

fn sort_button(gui: &Gui, sort: Sort, x: i32, y: i32) -> Widget {
    let (sprite, key) = match sort {
        Sort::Presence => ("friends/sort_presence", "gui.friends.sort.presence"),
        Sort::Name => ("friends/sort_alphabetical", "gui.friends.sort.alphabetical"),
    };
    let label = gv(gui, "gui.friends.sort", &t(gui, key));
    Widget::new(SORT, Kind::Icon(sprite, 16), x, y, 20, 20, chars(&label)).with_tooltip(gui, &label)
}

fn search_field(gui: &Gui, search: &str, key: &str, (x, y, width): (i32, i32, i32)) -> Widget {
    let hint = t(gui, key);
    let mut field = TextField::new(chars(&hint));
    field.replace(search.chars().collect(), usize::MAX);
    Widget::new(SEARCH, Kind::Field(Box::new(field)), x, y, width, 20, Vec::new()).named(hint)
}

fn overlay_list(x: i32, y: i32, h: i32) -> List {
    let mut l = List::new(x, y, WIDTH, h.max(0), ROW, 20);
    l.background = false;
    l.separators = false;
    l.bar_gap = 0;
    l.keyboard_reveal = Some(l.step);
    l.content = 0;
    l
}

/// Text of the list, its centred lines cut at 200, on a component of 208 that takes the focus.
fn list_text(gui: &Gui, w: &mut World, x: i32, top: i32, text: &str) -> Widget {
    w.text = rc_text::wrap(gui, &chars(&format!("§7{text}")), (ROW - 8) as f32);
    let h = 9 * w.text.len() as i32 + 8;
    let area = Kind::Area { sound: false, outline: true, extra: 0 };
    let name = crate::widgets::text_of(&chars(text));
    let mut wd = Widget::new(TEXT, area, x + MARGIN, top, ROW, h, Vec::new()).named(name);
    wd.in_list = true;
    wd
}

/// Text alone in the middle of the list, under a picture of that height if any.
fn centred_text(gui: &Gui, w: &mut World, l: &mut List, text: &str, above: i32) -> Widget {
    let mut wd = list_text(gui, w, l.x, 0, text);
    l.content = above + wd.h;
    wd.y = above + ((l.h - l.content) / 2).max(0);
    l.rows.push((wd.y, wd.h));
    wd
}

/// Text with a link in the place of its argument.
fn linked(gui: &Gui, key: &str, link: &str) -> String {
    tr(&gui.lang, key, &[format!("§n{}§r§7", t(gui, link))])
}

/// Row of a player from `top`: its button, over the head.
fn profile_row(gui: &Gui, w: &mut World, l: &mut List, top: i32, p: Player, online: bool) -> Widget {
    let i = w.lines.len() as u32;
    let area = Kind::Area { sound: true, outline: false, extra: 0 };
    let status = crate::widgets::text_of(&chars(&status(gui, p.uuid, online).0));
    let mut b = Widget::new(PROFILE + i, area, l.x + MARGIN + 1, top + 2, 24, 24, Vec::new())
        .with_tooltip(gui, &t(gui, "gui.friends.player_options"))
        .saying(|s| {
            let what = tr(&gui.lang, "gui.friends.narration.button.player_options", &[p.name.clone()]);
            s.title = Some(tr(&gui.lang, "gui.narrate.button", &[what]));
            s.before = format!("{}. {status}. ", p.name);
        });
    b.in_list = true;
    push_line(w, l, top, p);
    b
}

fn push_line(w: &mut World, l: &mut List, top: i32, p: Player) {
    w.lines.push(Line { top, uuid: p.uuid, name: p.name });
    l.rows.push((top, ROW_H));
    l.content = top + ROW_H;
}

/// Text and colour under the name of a player.
fn status(gui: &Gui, uuid: u128, online: bool) -> (String, u32) {
    let state = if online { "online" } else { "offline" };
    let text = t(gui, &format!("gui.friends.presence.status.{state}"));
    // Last known block list: a refresh in progress never holds the frame.
    let text = if rc_client::session::is_blocked_last_known(uuid) {
        tr(&gui.lang, "gui.player_options.status.blocked", &[text])
    } else if rc_client::chat::is_hidden(uuid) {
        tr(&gui.lang, "gui.player_options.status.muted", &[text])
    } else {
        text
    };
    (text, if online { 0xff00_ff00 } else { 0xffa0_a0a0 })
}

/// What the player types, as it is compared with the names.
fn needle(search: &str) -> String {
    search.trim().to_lowercase()
}

impl World {
    fn online(&self, uuid: u128) -> bool {
        self.players.iter().any(|p| p.uuid == uuid)
    }

    /// Title of the players screen: with the name of the server or of the world, if known.
    pub(super) fn players_title(&self, gui: &Gui) -> String {
        if self.server_name.is_empty() {
            return t(gui, "gui.player_interactions.title");
        }
        tr(&gui.lang, "gui.player_interactions.title.full", std::slice::from_ref(&self.server_name))
    }

    /// Players of a page, before the search, the local player left out: "All" = online players, then
    /// those met this connection and the senders of the chat log (both offline); "Muted" and
    /// "Blocked" = online players only.
    pub(super) fn social_players(&self, page: u8, hidden: &[u128]) -> Vec<Player> {
        let mut out = match page {
            0 => {
                let mut out = self.players.clone();
                // Newest message first: the name of the oldest message of a sender wins.
                let mut senders: Vec<&Player> = Vec::new();
                for p in self.chat_log.iter().rev().flatten() {
                    match senders.iter_mut().find(|s| s.uuid == p.uuid) {
                        Some(s) => *s = p,
                        None => senders.push(p),
                    }
                }
                for p in self.spotted.iter().chain(senders) {
                    if !out.iter().any(|o| o.uuid == p.uuid) {
                        out.push(p.clone());
                    }
                }
                out
            }
            1 => self.players.iter().filter(|p| hidden.contains(&p.uuid)).cloned().collect(),
            _ => self.players.iter().filter(|p| rc_client::session::is_blocked(p.uuid)).cloned().collect(),
        };
        out.retain(|p| p.uuid != self.local);
        out
    }

    /// Order of the players: the version-2 identifiers last; within each, names starting with a letter,
    /// a digit or `_` first; then those online if asked for, and by name ignoring case.
    pub(super) fn sort_social(&self, list: &mut [Player]) {
        let plain = |p: &Player| {
            let first = p.name.chars().next().filter(|_| !p.name.trim().is_empty());
            first.is_some_and(|c| c == '_' || c.is_ascii_alphanumeric())
        };
        list.sort_by_cached_key(|p| {
            let away = self.sort == Sort::Presence && !self.online(p.uuid);
            ((p.uuid >> 76) & 0xf == 2, !plain(p), away, fold_case(&p.name))
        });
    }

    /// Players shown: chosen when the page, the search or the order changes and on return to the
    /// screen; until then the rows stay in place, whoever arrives, leaves or is muted.
    fn choose_players(&mut self, search: &str) {
        let wanted = (self.social_page, needle(search), self.sort);
        if self.shown_for.as_ref() == Some(&wanted) {
            return;
        }
        let mut list = self.social_players(self.social_page, &rc_client::chat::hidden_players());
        self.nobody = list.is_empty();
        list.retain(|p| p.name.to_lowercase().contains(&wanted.1));
        self.sort_social(&mut list);
        self.shown = list.iter().map(|p| p.uuid).collect();
        for p in list {
            if !self.seen.iter().any(|s| s.uuid == p.uuid) {
                self.seen.push(p);
            }
        }
        self.shown_for = Some(wanted);
    }

    /// The rows are chosen again at the next layout.
    pub(crate) fn choose_again(&mut self) {
        self.shown_for = None;
    }

    /// Friends and requests the account and the last answer of the service give; true if they changed.
    pub(crate) fn set_friends(&mut self, version: u32, requests: bool) -> bool {
        if self.friends_version == Some((version, requests)) {
            return false;
        }
        self.friends_version = Some((version, requests));
        (self.friends_state, self.friends) = rc_client::friends::last();
        self.requests_allowed = requests;
        true
    }
}

/// "Other Players": tabs, order and search, players (29 per row), text of an empty page.
pub(super) fn build_players(gui: &Gui, w: &mut World, search: &str, sw: i32, sh: i32) -> (Vec<Widget>, Option<List>) {
    let x = left(sw);
    let everyone = w.social_players(0, &[]).len();
    let mut v = tabs(
        Id::Social,
        x,
        &[
            tr(&gui.lang, "gui.player_interactions.tab_all", &[everyone.to_string()]),
            t(gui, "gui.player_interactions.tab_muted"),
            t(gui, "gui.player_interactions.tab_blocked"),
        ],
    );
    v.push(sort_button(gui, w.sort, x + MARGIN, 52));
    v.push(search_field(gui, search, "gui.player_interactions.search", (x + 29, 52, 185)));
    let mut l = overlay_list(x, 79, sh - 97);
    w.lines.clear();
    w.text.clear();
    w.choose_players(search);
    const ACCOUNT: &str = "gui.player_interactions.empty_blocked.link";
    if w.shown.is_empty() {
        let text = match w.social_page {
            _ if !w.nobody => t(gui, "gui.player_interactions.search.no_results"),
            0 => t(gui, "gui.player_interactions.empty"),
            1 => t(gui, "gui.player_interactions.empty_muted"),
            _ => linked(gui, "gui.player_interactions.empty_blocked", ACCOUNT),
        };
        v.push(centred_text(gui, w, &mut l, &text, 0));
        return (v, Some(l));
    }
    for i in 0..w.shown.len() {
        let uuid = w.shown[i];
        let p = Player { uuid, name: w.name_of(uuid).to_owned() };
        let online = w.online(uuid);
        v.push(profile_row(gui, w, &mut l, 3 + ROW_H * i as i32, p, online));
    }
    if w.social_page == 2 && needle(search).is_empty() {
        v.push(footer(gui, w, &mut l, &linked(gui, "gui.player_interactions.manage_account_footer", ACCOUNT)));
    }
    (v, Some(l))
}

/// Text under the last row.
fn footer(gui: &Gui, w: &mut World, l: &mut List, text: &str) -> Widget {
    let wd = list_text(gui, w, l.x, l.content + 6, text);
    l.rows.push((wd.y, wd.h));
    l.content = wd.y + wd.h;
    wd
}

/// "Friends": the friends of the account, or the requests received and sent.
pub(super) fn build_friends(gui: &Gui, w: &mut World, search: &str, sw: i32, sh: i32) -> (Vec<Widget>, Option<List>) {
    let x = left(sw);
    let mut v = tabs(
        Id::Friends,
        x,
        &[
            t(gui, "gui.friends.tab_friends"),
            tr(&gui.lang, "gui.friends.requests_count", &[w.friends.incoming.len().to_string()]),
        ],
    );
    w.lines.clear();
    w.text.clear();
    if w.friends_page == 0 { friends_page(gui, w, search, x, sh, &mut v) } else { requests_page(gui, w, search, x, sh, &mut v) }
}

/// Text in the place of both pages when the last reading failed.
fn failure(state: State) -> Option<&'static str> {
    match state {
        State::Loading | State::Read => None,
        State::Unavailable => Some("gui.friends.error.temporary_unavailable"),
        State::NoProfile => Some("gui.friends.error.user_may_lack_active_profile"),
        State::Unauthorized => Some("gui.friends.error.unauthorized"),
        State::Failed => Some("gui.friends.error.generic"),
    }
}

fn friends_page(gui: &Gui, w: &mut World, search: &str, x: i32, sh: i32, v: &mut Vec<Widget>) -> (Vec<Widget>, Option<List>) {
    let read = w.friends_state == State::Read;
    v.push(name_button(gui, &w.local_name, x + MARGIN + 31, 54));
    // Visibility chosen for the friends: never sent from here, they see the account offline.
    let label = gv(gui, "options.sharePresence", &t(gui, "options.sharePresence.none"));
    let name = t(gui, "options.sharePresence.none.name");
    let about = format!("{name}\n§7{}", t(gui, "options.sharePresence.none.description"));
    v.push(
        Widget::new(INERT, Kind::Icon("friends/presence_none", 16), x + 194, 54, 20, 20, chars(&label))
            .with_tooltip(gui, &about)
            .inactive(),
    );
    v.push(sort_button(gui, w.sort, x + MARGIN, 85));
    let mut field = search_field(gui, search, "gui.friends.enter_nickname", (x + 30, 85, 160));
    field.active = read;
    if let Kind::Field(f) = &mut field.kind {
        f.editable = read;
    }
    v.push(field);
    let send = t(gui, "gui.friends.send_request");
    v.push(
        Widget::new(INERT, Kind::Icon("friends/send_request", 15), x + 194, 85, 20, 20, chars(&send))
            .with_tooltip(gui, &send)
            .inactive(),
    );
    let mut l = overlay_list(x, 109, sh - 127);
    const ACCOUNT: &str = "gui.friends.empty_state.link";
    if let Some(key) = failure(w.friends_state) {
        v.push(centred_text(gui, w, &mut l, &t(gui, key), 0));
    } else if read && w.friends.friends.is_empty() {
        // Under the picture of 48 and 8 pixels.
        v.push(centred_text(gui, w, &mut l, &linked(gui, "gui.friends.empty_state", ACCOUNT), 56));
    } else if read {
        let wanted = needle(search);
        let mut list = found(&w.friends.friends, &wanted);
        list.sort_by_cached_key(|p| (w.sort == Sort::Presence && !w.online(p.uuid), fold_case(&p.name)));
        if list.is_empty() {
            v.push(centred_text(gui, w, &mut l, &t(gui, "gui.friends.search.no_results"), 0));
        } else {
            for (i, p) in list.into_iter().enumerate() {
                let online = w.online(p.uuid);
                v.push(profile_row(gui, w, &mut l, ROW_H * i as i32, p, online));
            }
            if wanted.is_empty() {
                v.push(footer(gui, w, &mut l, &linked(gui, "gui.friends.manage_account_footer", ACCOUNT)));
            }
        }
    }
    (std::mem::take(v), Some(l))
}

fn found(list: &[Friend], needle: &str) -> Vec<Player> {
    let kept = list.iter().filter(|f| f.name.to_lowercase().contains(needle));
    kept.map(|f| Player { uuid: f.uuid, name: f.name.clone() }).collect()
}

fn requests_page(gui: &Gui, w: &mut World, search: &str, x: i32, sh: i32, v: &mut Vec<Widget>) -> (Vec<Widget>, Option<List>) {
    let all = w.friends.incoming.len() + w.friends.outgoing.len();
    let listed = w.friends_state == State::Read && w.requests_allowed && all > 0;
    let searched = listed && all >= SEARCHED_REQUESTS;
    if searched {
        v.push(search_field(gui, search, "gui.friends.pending.search", (x + MARGIN, 52, ROW)));
    }
    let mut l = if searched { overlay_list(x, 79, sh - 97) } else { overlay_list(x, 47, sh - 65) };
    let wanted = if searched { needle(search) } else { String::new() };
    let (incoming, outgoing) = (found(&w.friends.incoming, &wanted), found(&w.friends.outgoing, &wanted));
    let alone = if let Some(key) = failure(w.friends_state) {
        Some(key)
    } else if w.friends_state == State::Loading {
        None
    } else if !w.requests_allowed {
        Some("gui.friends.pending.disabled")
    } else if all == 0 {
        Some("gui.friends.pending.empty")
    } else if incoming.is_empty() && outgoing.is_empty() {
        Some("gui.friends.pending.search.no_results")
    } else {
        None
    };
    if let Some(key) = alone {
        v.push(centred_text(gui, w, &mut l, &t(gui, key), 0));
    }
    if !listed || alone.is_some() {
        return (std::mem::take(v), Some(l));
    }
    let right = x + MARGIN + ROW;
    for (received, list) in [(true, incoming), (false, outgoing)] {
        if list.is_empty() {
            continue;
        }
        let title = t(gui, if received { "gui.friends.pending.received" } else { "gui.friends.pending.sent" });
        let mut title = Widget::new(TEXT, Kind::Title, x + MARGIN, l.content, ROW, 17, chars(&title));
        title.in_list = true;
        v.push(title);
        l.rows.push((l.content, 17));
        l.content += 17;
        for p in list {
            let top = l.content;
            let buttons: &[(&'static str, i32, i32, &str, &str)] = if received {
                &[
                    ("friends/accept", 18, right - 44, "gui.friends.accept", "gui.friends.accept.tooltip"),
                    ("friends/reject", 18, right - 20, "gui.friends.decline", "gui.friends.decline.tooltip"),
                ]
            } else {
                &[("friends/cancel", 12, right - 20, "gui.friends.cancel_request", "gui.friends.cancel_request")]
            };
            for &(sprite, size, bx, label, tip) in buttons {
                let mut b = Widget::new(INERT, Kind::Icon(sprite, size), bx, top + 4, 20, 20, chars(&t(gui, label)))
                    .with_tooltip(gui, &t(gui, tip))
                    .inactive();
                b.in_list = true;
                v.push(b);
            }
            push_line(w, &mut l, top, p);
        }
    }
    (std::mem::take(v), Some(l))
}

/// Name of a player, a text to click that copies it.
fn name_button(gui: &Gui, name: &str, x: i32, y: i32) -> Widget {
    let area = Kind::Area { sound: true, outline: false, extra: 0 };
    let width = rc_text::width(gui, &chars(name));
    Widget::new(NAME, area, x, y, width, 9, chars(name))
        .with_tooltip(gui, &t(gui, "chat.copy"))
        .saying(|s| {
            let what = tr(&gui.lang, "gui.friends.my_profile_name.narration", &[name.to_owned()]);
            s.title = Some(tr(&gui.lang, "gui.narrate.button", &[what]));
        })
}

/// Top left corner of the 320 × 160 of the player options: portrait of 110, then the column at 120.
fn options_corner(sw: i32, sh: i32) -> (i32, i32) {
    ((sw - 320) / 2, 21 + (sh - 54 - 160) / 2)
}

/// Options of a player: portrait, name to copy, friend request, muting, report.
pub(super) fn build_options(gui: &Gui, w: &World, sw: i32, sh: i32) -> (Vec<Widget>, Option<List>) {
    let (x, y) = options_corner(sw, sh);
    let x = x + 120;
    let (uuid, name) = (w.profile.uuid, w.profile.name.as_str());
    let mut v = vec![name_button(gui, name, x + 31, y + 24)];
    let has = |l: &[Friend]| l.iter().any(|f| f.uuid == uuid);
    if has(&w.friends.incoming) {
        for (dx, sprite, key) in [(0, "friends/accept", "gui.friends.accept"), (102, "friends/reject", "gui.friends.decline")] {
            let label = chars(&t(gui, key));
            v.push(
                Widget::new(INERT, Kind::IconText(sprite, 18, 18), x + dx, y + 67, 98, 20, label)
                    .with_tooltip(gui, &t(gui, &format!("{key}.tooltip")))
                    .inactive(),
            );
        }
    } else {
        let (kind, key) = if has(&w.friends.friends) {
            (Kind::Button, "gui.player_options.unfriend")
        } else if has(&w.friends.outgoing) {
            (Kind::IconText("friends/cancel", 12, 12), "gui.player_options.cancel_request")
        } else {
            (Kind::Button, "gui.player_options.send_request")
        };
        v.push(Widget::new(INERT, kind, x, y + 67, 200, 20, chars(&t(gui, key))).inactive());
    }
    let key = if rc_client::chat::is_hidden(uuid) { "gui.player_options.unmute" } else { "gui.player_options.mute" };
    v.push(Widget::button(MUTE, x, y + 93, 200, &t(gui, key)).with_tooltip(gui, &t(gui, &format!("{key}.tooltip"))));
    v.push(
        Widget::button(INERT, x, y + 119, 200, &t(gui, "gui.player_options.report"))
            .with_tooltip(gui, &t(gui, "gui.player_options.report.tooltip.disabled"))
            .inactive(),
    );
    v.push(Widget::button(DONE, (sw - 200) / 2, sh - 26, 200, &t(gui, "gui.done")));
    (v, Some(List::new(0, 21, sw, sh - 54, 320, 20)))
}

// ---------- Input ----------

/// Click before the components get it: the link of a text, the row of a player beside its button,
/// outside the panel. `Some`: the click is used, with what follows.
pub(crate) fn clicked(
    id: Id,
    gui: &Gui,
    w: &World,
    panel: &mut Panel,
    m: (f32, f32),
    button: u8,
) -> Option<Vec<Event>> {
    if button != 0 || !is_overlay(id) {
        return None;
    }
    let l = panel.list.as_ref()?;
    match panel.at(m).map(|i| &panel.widgets[i]) {
        Some(wd) if wd.id == TEXT && !w.text.is_empty() => {
            let link = link_at(gui, &w.text, l.x + WIDTH / 2, l.screen_y(wd.y) + 4, m);
            // Only the text under a list of players sounds.
            let sound = link && !w.lines.is_empty();
            panel.keyboard = false;
            panel.focus_widget(TEXT);
            panel.clicks += u32::from(sound);
            Some(if link { vec![Event::Press(LINK)] } else { Vec::new() })
        }
        Some(_) => None,
        None => {
            if let Some(i) = w.lines.iter().position(|line| in_row(l, line, m)) {
                panel.keyboard = false;
                panel.focus_widget(PROFILE + i as u32);
                return Some(Vec::new());
            }
            let (x, bottom) = (left(gui.width as i32) - 8, gui.height as i32 - 10);
            let (mx, my) = (m.0 as i32, m.1 as i32);
            let inside = (x..x + WIDTH + 16).contains(&mx) && (39..bottom).contains(&my);
            (!inside).then(|| vec![Event::Press(CLOSE)])
        }
    }
}

/// The mouse is on the row of a player, in the area of the list.
fn in_row(l: &List, line: &Line, m: (f32, f32)) -> bool {
    let (x, y) = ((l.x + MARGIN) as f32, l.screen_y(line.top) as f32);
    (x..x + ROW as f32).contains(&m.0)
        && (y..y + ROW_H as f32).contains(&m.1)
        && (l.y as f32..(l.y + l.h) as f32).contains(&m.1)
}

/// The mouse is on the underlined characters of lines centred on `cx`, the first one at `y`.
fn link_at(m: &dyn rc_text::Metrics, lines: &[Vec<StyledChar>], cx: i32, y: i32, at: (f32, f32)) -> bool {
    let row = ((at.1 - y as f32) / 9.0).floor();
    if row < 0.0 {
        return false;
    }
    let Some(line) = lines.get(row as usize) else { return false };
    let dx = at.0 - (cx - rc_text::width(m, line) / 2) as f32;
    let i = (0..line.len()).find(|&i| dx < rc_text::width(m, &line[..=i]) as f32);
    dx >= 0.0 && i.is_some_and(|i| line[i].style.underlined)
}

/// Tab chosen with Ctrl, the focus following if it was on a tab.
pub(crate) fn ctrl_tab(id: Id, w: &World, panel: &mut Panel, k: KeyCode, mods: ModifiersState) -> Option<Event> {
    if !is_overlay(id) || !mods.control_key() {
        return None;
    }
    let n = tab_widths(id).len();
    let to = if k == KeyCode::Tab {
        (page(id, w) + if mods.shift_key() { n - 1 } else { 1 }) % n
    } else {
        ((crate::create_world::digit(k)? + 9) % 10).min(n - 1)
    };
    panel.note_key(k);
    if tab_with_focus(panel).is_some() {
        panel.focus_widget(TAB + to as u32);
    }
    Some(Event::Press(TAB + to as u32))
}

fn tab_with_focus(panel: &Panel) -> Option<u32> {
    let id = panel.widgets.get(panel.focus?)?.id;
    (TAB..TAB + 3).contains(&id).then(|| id - TAB)
}

/// Key of the components, with the rules of the tabs: Tab only reaches the one shown, an arrow
/// that reaches another shows it.
pub(crate) fn key(id: Id, w: &World, panel: &mut Panel, k: KeyCode, mods: ModifiersState, out: &mut Vec<Event>) -> bool {
    let shown = TAB + page(id, w) as u32;
    let others = |panel: &mut Panel, active: bool| {
        for x in panel.widgets.iter_mut().filter(|x| (TAB..TAB + 3).contains(&x.id) && x.id != shown) {
            x.active = active;
        }
    };
    if k == KeyCode::Tab {
        others(panel, false);
    }
    let used = panel.key(k, mods, out);
    others(panel, true);
    if let Some(i) = tab_with_focus(panel)
        && TAB + i != shown
    {
        out.push(Event::Press(TAB + i));
    }
    used
}

/// Event of these screens.
pub(super) fn handle(id: Id, e: &Event, gui: &Gui, w: &mut World, search: &str, out: &mut Vec<Action>) -> Step {
    match *e {
        Event::Press(CLOSE) => Step::Pop(1),
        Event::Press(b) if (TAB..TAB + 3).contains(&b) => {
            let to = (b - TAB) as u8;
            if usize::from(to) == page(id, w) {
                return Step::None;
            }
            if id == Id::Friends {
                w.friends_page = to;
            } else {
                w.social_page = to;
                out.extend(narration::empty_page(gui, w, search, w.searching).map(Action::Say));
            }
            Step::Rebuild
        }
        Event::Press(SORT) => {
            w.sort = if w.sort == Sort::Presence { Sort::Name } else { Sort::Presence };
            if id == Id::Social {
                out.extend(narration::empty_page(gui, w, search, w.searching).map(Action::Say));
            }
            Step::Rebuild
        }
        Event::Edit(SEARCH) => {
            if id == Id::Social {
                out.extend(narration::empty_page(gui, w, search, true).map(Action::Say));
            }
            Step::Rebuild
        }
        // The text is only pressed from the keyboard: a click goes through `clicked`.
        Event::Press(LINK | TEXT) if w.text.iter().flatten().any(|c| c.style.underlined) => {
            w.url = if id == Id::Friends { PRIVACY_URL } else { BLOCKING_URL }.to_owned();
            Step::Open(Id::Confirm(Confirm::Link))
        }
        Event::Press(NAME) => {
            let name = if id == Id::PlayerOptions { &w.profile.name } else { &w.local_name };
            crate::widgets::copy_to_clipboard(name.clone());
            Step::None
        }
        Event::Press(MUTE) => {
            let hide = !rc_client::chat::is_hidden(w.profile.uuid);
            rc_client::chat::set_hidden(w.profile.uuid, hide);
            out.push(Action::HidePlayer(hide, w.profile.name.clone()));
            Step::Rebuild
        }
        Event::Press(b) if b >= PROFILE => {
            let Some(line) = w.lines.get((b - PROFILE) as usize) else { return Step::None };
            w.profile = Player { uuid: line.uuid, name: line.name.clone() };
            Step::Open(Id::PlayerOptions)
        }
        _ => Step::None,
    }
}

// ---------- Drawing ----------

/// Draws the 24 × 24 head of a player: (row, player), top left corner.
pub type Heads<'a> = &'a mut dyn FnMut(&mut Gui, &wgpu::Queue, (usize, u128), (i32, i32));

/// Place of the head drawn out of the rows among the heads of a frame.
const PROFILE_HEAD: usize = 79;

/// Head in its black frame, then the name and the state on its right.
#[allow(clippy::too_many_arguments)]
fn draw_profile(
    gui: &mut Gui,
    q: &wgpu::Queue,
    look: Look,
    (uuid, name): (u128, &str),
    (x, y): (i32, i32),
    (state, color): (&str, u32),
    heads: &mut dyn FnMut(&mut Gui, &wgpu::Queue, (usize, u128), (i32, i32)),
) {
    gui.fill(x as f32, y as f32, (x + 26) as f32, (y + 26) as f32, 0xff00_0000);
    heads(gui, q, (PROFILE_HEAD, uuid), (x + 1, y + 1));
    let width = rc_text::width(gui, &chars(name));
    let hovered = look.over((x + 31, y + 3, width, 9));
    crate::widgets::button_cursor(hovered, true);
    let name = if look.lit(NAME, hovered) { format!("§n{name}") } else { name.to_owned() };
    gui.text(q, &chars(&name), (x + 31) as f32, (y + 3) as f32, 0xffff_ffff, true, 0);
    gui.text(q, &chars(state), (x + 31) as f32, (y + 14) as f32, color, true, 0);
}

/// Panel, tabs and header of the screens, under their components.
pub(crate) fn draw(
    id: Id,
    gui: &mut Gui,
    q: &wgpu::Queue,
    w: &World,
    panel: &Panel,
    (look, time): (Look, f64),
    heads: &mut dyn FnMut(&mut Gui, &wgpu::Queue, (usize, u128), (i32, i32)),
) {
    let (sw, sh) = (gui.width as i32, gui.height as i32);
    let white = 0xffff_ffff;
    if id == Id::PlayerOptions {
        let (x, y) = options_corner(sw, sh);
        let (state, color) = status(gui, w.profile.uuid, w.online(w.profile.uuid));
        draw_profile(gui, q, look, (w.profile.uuid, &w.profile.name), (x + 120, y + 21), (&state, color), heads);
        return;
    }
    let x = left(sw);
    let sprite = |gui: &mut Gui, name: &str, [x, y, w, h]: [i32; 4]| {
        gui.sprite(name, x as f32, y as f32, w as f32, h as f32, white);
    };
    sprite(gui, "friends/background", [x - 8, 39, 236, sh - 48]);
    let has = |id: u32| panel.get(id).is_some();
    if id == Id::Friends && w.friends_page == 0 {
        sprite(gui, "friends/background_light", [x, 47, WIDTH, 33]);
        sprite(gui, "friends/list_separator_top", [x, 80, WIDTH, 2]);
        // This client never tells the service that it is there.
        let away = t(gui, "gui.friends.presence.status.offline");
        let me = (w.local, w.local_name.as_str());
        draw_profile(gui, q, look, me, (x + MARGIN, 51), (&away, 0xffa0_a0a0), heads);
    } else if has(SEARCH) {
        sprite(gui, "friends/background_light", [x, 47, WIDTH, 30]);
        sprite(gui, "friends/list_separator_top", [x, 77, WIDTH, 2]);
    }
    for wd in panel.widgets.iter().filter(|wd| (TAB..TAB + 3).contains(&wd.id)) {
        let selected = (wd.id - TAB) as usize == page(id, w);
        let hovered = look.over((wd.x, wd.y, wd.w, wd.h));
        let name = match (selected, look.lit(wd.id, hovered)) {
            (true, false) => "friends/tab_selected",
            (false, false) => "friends/tab",
            (true, true) => "friends/tab_focused",
            (false, true) => "friends/tab_highlighted",
        };
        sprite(gui, name, [wd.x, wd.y, wd.w, wd.h]);
        crate::widgets::button_cursor(hovered, true);
        if selected {
            let line = rc_text::width(gui, &wd.msg).min(wd.w - 4);
            let (lx, ly) = (wd.x + (wd.w - line) / 2, wd.y + wd.h - 2);
            gui.fill(lx as f32, ly as f32, (lx + line) as f32, (ly + 1) as f32, white);
        }
        let top = wd.y + i32::from(!selected);
        let (r, b) = (wd.x + wd.w - 1, wd.y + wd.h);
        crate::widgets::scrolling_text(gui, q, &wd.msg, wd.x + 1, top, r, b, white, time);
    }
    if id == Id::Friends
        && w.friends_state == State::Loading
        && let Some(l) = &panel.list
    {
        let key = if w.friends_page == 0 { "gui.friends.loading_friends" } else { "gui.friends.loading_requests" };
        let y = l.y + (l.h - 28) / 2;
        crate::widgets::centered(gui, q, &chars(&t(gui, key)), sw / 2, y + 2, white);
        crate::widgets::centered(gui, q, &chars(dots(time)), sw / 2, y + 17, 0xff80_8080);
    }
}

/// Dots of a wait, moving every 300 ms.
pub(super) fn dots(time: f64) -> &'static str {
    const DOTS: [&str; 4] = ["O o o", "o O o", "o o O", "o O o"];
    DOTS[((time * 1000.0) as u64 / 300 % 4) as usize]
}

/// Players and text of the list, in its clip.
pub(crate) fn draw_rows(
    id: Id,
    gui: &mut Gui,
    q: &wgpu::Queue,
    w: &World,
    l: &List,
    (look, time): (Look, f64),
    heads: &mut dyn FnMut(&mut Gui, &wgpu::Queue, (usize, u128), (i32, i32)),
) {
    let x = l.x + MARGIN;
    let requests = id == Id::Friends && w.friends_page == 1;
    for (i, line) in w.lines.iter().enumerate() {
        let y = l.screen_y(line.top);
        if y + ROW_H < l.y || y > l.y + l.h {
            continue;
        }
        let f = |v: i32| v as f32;
        gui.fill(f(x), f(y + 1), f(x + 26), f(y + 27), 0xff00_0000);
        heads(gui, q, (i % PROFILE_HEAD, line.uuid), (x + 1, y + 2));
        let name = chars(&line.name);
        if requests {
            gui.text(q, &name, f(x + 31), f(y + 11), 0xffff_ffff, true, 0);
            continue;
        }
        let online = w.online(line.uuid);
        if id == Id::Social && !online {
            gui.fill(f(x + 1), f(y + 2), f(x + 25), f(y + 26), 0xbe00_0000);
        }
        gui.text(q, &name, f(x + 31), f(y + 5), 0xffff_ffff, true, 0);
        let button = PROFILE + i as u32;
        let hovered = look.mouse.is_some_and(|m| in_row(l, line, m));
        let on_button = hovered && look.over((x + 1, y + 2, 24, 24));
        crate::widgets::button_cursor(on_button, true);
        if look.lit(button, hovered) {
            gui.fill(f(x + 1), f(y + 2), f(x + 25), f(y + 26), 0xa090_9090);
            let lit = look.lit(button, on_button);
            let sprite = if lit { "friends/profile_highlighted" } else { "friends/profile" };
            gui.sprite(sprite, f(x + 1), f(y + 2), 24.0, 24.0, 0xffff_ffff);
        }
        let (state, color) = status(gui, line.uuid, online);
        let state = chars(&state);
        let (sx, room) = (x + 31, ROW - 31 - 2);
        if rc_text::width(gui, &state) <= room {
            gui.text(q, &state, f(sx), f(y + 16), color, true, 0);
        } else {
            let zone = [sx, y + 15, sx + room, y + 24];
            crate::widgets::scrolling_text_at(gui, q, &state, sx + room / 2, zone, color, time);
        }
        let outline = if look.focus == Some(button) {
            Some(0xffff_ffff)
        } else {
            hovered.then_some(0xff80_8080)
        };
        if let Some(color) = outline {
            let (x0, y0, x1, y1) = (f(x - 1), f(y), f(x + ROW), f(y + ROW_H - 1));
            gui.fill(x0, y0, x1, y0 + 1.0, color);
            gui.fill(x0, y1 - 1.0, x1, y1, color);
            gui.fill(x0, y0 + 1.0, x0 + 1.0, y1 - 1.0, color);
            gui.fill(x1 - 1.0, y0 + 1.0, x1, y1 - 1.0, color);
        }
    }
    if w.text.is_empty() {
        return;
    }
    let Some(&(top, _)) = l.rows.last() else { return };
    let (cx, y) = (l.x + WIDTH / 2, l.screen_y(top));
    if id == Id::Friends && w.friends_page == 0 && w.friends_state == State::Read && w.friends.friends.is_empty() {
        gui.sprite("friends/illustrations_00", (cx - 64) as f32, (y - 56) as f32, 128.0, 48.0, 0xffff_ffff);
    }
    for (k, line) in w.text.iter().enumerate() {
        crate::widgets::centered(gui, q, line, cx, y + 4 + 9 * k as i32, 0xffff_ffff);
    }
    let on_link = |m| l.y as f32 <= m.1 && m.1 < (l.y + l.h) as f32 && link_at(gui, &w.text, cx, y + 4, m);
    let hovered = look.mouse.is_some_and(on_link);
    crate::widgets::button_cursor(hovered, true);
}

/// Portrait of the player options, over their components.
pub(crate) fn draw_portrait(gui: &mut Gui, w: &World, mouse: Option<(f32, f32)>, time: f64) {
    let (x, y) = options_corner(gui.width as i32, gui.height as i32);
    let rect = [x as f32, y as f32, (x + 110) as f32, (y + 160) as f32];
    let mouse = mouse.unwrap_or(((x + 55) as f32, (y + 80) as f32));
    let ticks = (time * 20.0) as u32;
    crate::special::request_model(gui, crate::special::ModelReq::Portrait { uuid: w.profile.uuid, rect, mouse, ticks });
}

/// Players whose head the screen `id` shows.
pub(crate) fn heads_wanted(id: Id, w: &World) -> Vec<u128> {
    let mut wanted: Vec<u128> = w.lines.iter().map(|line| line.uuid).collect();
    match id {
        Id::PlayerOptions => wanted = vec![w.profile.uuid],
        Id::Friends => wanted.push(w.local),
        _ => {}
    }
    wanted
}

#[cfg(test)]
#[path = "social/tests.rs"]
mod tests;
