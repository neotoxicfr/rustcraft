//! Out-of-world screens (`docs/specs/title-screen-servers.md`): title screen (panorama, logo,
//! splash, buttons, opening fade). Own screen stack; the options screens open
//! on top through [`crate::menus::Menus`] (action [`Action::Menu`]).

use std::time::Instant;

use rc_audio::JavaRandom;
use rc_text::{Component, StyledChar};
use winit::keyboard::{KeyCode, ModifiersState};

use crate::gui::{Gui, TextContext};
use crate::kept_text::Kept;
use crate::menus;
use crate::options::Options;
use crate::server_list::{Column, DirectJoin, EditOut, EditServer, Multiplayer, Out as MpOut};
use crate::servers::ServerEntry;
use crate::widgets::{self, Event, Kind, Panel, Widget, chars, tr};

/// Version shown at the bottom left of the title screen.
pub const VERSION_NAME: &str = "26.3";

/// Key of the mode in the window title: private singleplayer, singleplayer open to the LAN, server;
/// `lan_guest`: server joined from the local network part of the list.
pub fn title_mode_key(solo: bool, published: bool, lan_guest: bool) -> &'static str {
    match (solo, if solo { published } else { lan_guest }) {
        (true, false) => "title.singleplayer",
        (_, true) => "title.multiplayer.lan",
        (false, false) => "title.multiplayer.other",
    }
}

mod narration;

#[test]
fn window_title_names_an_open_lan_world() {
    assert_eq!(title_mode_key(true, false, false), "title.singleplayer");
    assert_eq!(title_mode_key(true, true, false), "title.multiplayer.lan");
    assert_eq!(title_mode_key(false, false, false), "title.multiplayer.other");
}

/// Request for a screen to the application.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Closing the game ("Quit Game").
    Quit,
    /// Options screen to open on top (options, language, accessibility).
    Menu(Vec<menus::Id>),
    /// Connection to the entry's server.
    Connect(ServerEntry),
    /// Writing `options.txt` (`lastServer` changed).
    SaveOptions,
    /// "Cancel" during the connection.
    CancelConnect,
    /// Opening a world in singleplayer.
    OpenWorld(std::path::PathBuf, crate::world_list::Opening),
    /// Resource pack of the world to load before opening (`resources.zip`), or to remove.
    WorldPack(std::path::PathBuf),
    DropWorldPack,
    /// "Singleplayer" on the title screen: world screens (version data provided by the app).
    Singleplayer,
    /// Demo launch, "Play Demo" / "Reset Demo" of the title screen (version data provided by the app).
    PlayDemo,
    ResetDemo,
    /// System notification (title, message).
    Toast(Box<(Component, Option<Component>)>),
    /// Text for the narrator, after the others.
    Say(String),
    /// Narrator option changed: said, and shown in a notification.
    Narrator,
    /// Reply to the server's code of conduct: accepted, "do not warn again" box, text.
    Conduct { accepted: bool, remember: bool, text: String },
    /// "Disconnect" on the reconfiguration screen.
    LeaveServer,
}

// Confirmation (deletion).
const YES: u32 = 1;
const NO: u32 = 2;

// Title screen.
const SINGLEPLAYER: u32 = 1;
const MULTIPLAYER: u32 = 2;
const REALMS: u32 = 3;
const FRIENDS: u32 = 4;
const LANGUAGE: u32 = 5;
const ACCESSIBILITY: u32 = 6;
const OPTIONS: u32 = 7;
const QUIT: u32 = 8;
const PLAY_DEMO: u32 = 9;
const RESET_DEMO: u32 = 10;
const CREDITS: u32 = 11;

/// "Splash" text (§ 1.3): lines of the file, without the line that is never shown.
pub fn splash_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("This message will never appear"))
        .map(str::to_owned)
        .collect()
}

/// Day and month of the local date (system time zone, like the game).
fn day_month() -> (u32, u32) {
    let ms = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64);
    let (_, m, d, ..) = rc_sim::storage::local_datetime(ms);
    (d, m)
}

/// Splash choice (§ 1.3): fixed dates, otherwise draw (42: "<USERNAME> IS YOU").
pub fn pick_splash(lines: &[String], (day, month): (u32, u32), user: &str, rng: &mut JavaRandom) -> Option<String> {
    match (day, month) {
        (24, 12) => return Some("Merry X-mas!".into()),
        (1, 1) => return Some("Happy new year!".into()),
        (31, 10) => return Some("OOoooOOOoooo! Spooky!".into()),
        _ => {}
    }
    if lines.is_empty() {
        return None;
    }
    let n = lines.len() as i32;
    if rng.next_int_bounded(n) == 42 && !user.is_empty() {
        return Some(format!("{} IS YOU", user.to_uppercase()));
    }
    lines.get(rng.next_int_bounded(n) as usize).cloned()
}

struct Title {
    panel: Panel,
    size: (i32, i32),
    /// Text context the buttons were built in: a new language or new fonts rebuild them, like the
    /// game that lays a screen out again when it comes back on top (closing the language menu).
    built_for: Option<TextContext>,
    /// The buttons were built with the account's answer about multiplayer (see [`Title::layout`]).
    account_read: bool,
    splash: Option<Vec<StyledChar>>,
    /// Version, copyright and splash width, kept while the language and the fonts stay
    /// (`RUSTCRAFT_OPT_TITLE_TEXT_CACHE`; off: built again on every frame).
    texts: Kept<TitleTexts>,
    keep_texts: bool,
    /// Rare "Minceraft" logo.
    minceraft: bool,
    /// Opening fade (first title screen only): start at the first draw.
    fading: bool,
    fade_start: Option<Instant>,
    /// Accessibility onboarding opened before this screen (first launch): logo and edition stay
    /// opaque during the fade, like the game.
    keep_logo: bool,
}

impl Title {
    /// Buttons for this window size and text context. Until the account is read (`account_read`),
    /// multiplayer is offered without asking `refusal` (why it is refused), which would hold the
    /// window until the services answer; the buttons are built again once it is read.
    fn layout(&mut self, gui: &Gui, size: (i32, i32), account_read: bool, refusal: fn() -> Option<&'static str>) {
        let context = Some(gui.text_context());
        if self.size == size && self.built_for == context && self.account_read == account_read {
            return;
        }
        (self.size, self.built_for, self.account_read) = (size, context, account_read);
        let demo = rc_sim::demo::launch_demo()
            .then(|| crate::world_list::demo_world_present(&crate::world_list::demo_world_dir()));
        let refusal = if account_read { refusal() } else { None };
        let keyboard = self.panel.keyboard;
        self.panel = Panel::new(title_widgets(gui, size, demo, refusal));
        self.panel.keyboard = keyboard;
    }

    /// Opacities (logo and edition, rest of the screen) of the opening fade (§ 1.6): nothing before
    /// 1 s, then linear appearance until 2 s.
    fn alphas(&mut self) -> (f32, f32) {
        self.alphas_at(Instant::now())
    }

    /// [`Self::alphas`] at the instant `now` (the tests give it).
    fn alphas_at(&mut self, now: Instant) -> (f32, f32) {
        let rest = if self.fading {
            let start = *self.fade_start.get_or_insert(now);
            let k = (now.saturating_duration_since(start).as_secs_f32() / 2.0).clamp(0.0, 1.0);
            if k >= 1.0 {
                self.fading = false;
            }
            ((k - 0.5) * 2.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (if self.keep_logo { 1.0 } else { rest }, rest)
    }
}

/// Version line of the title screen, " Demo" appended for a demo launch.
fn version_line(demo: bool) -> String {
    let demo = if demo { " Demo" } else { "" };
    format!("Minecraft {VERSION_NAME}{demo}")
}

/// Texts of the title screen that only change with the language and the fonts.
struct TitleTexts {
    /// "Minecraft 26.3", bottom left.
    version: Vec<StyledChar>,
    /// Copyright notice, bottom right, and its width.
    credits: Vec<StyledChar>,
    credits_width: i32,
    /// The notice underlined (mouse over it), made at the first hover.
    credits_underlined: std::cell::OnceCell<Vec<StyledChar>>,
    splash_width: f32,
}

impl TitleTexts {
    fn new(gui: &Gui, splash: Option<&[StyledChar]>) -> TitleTexts {
        let credits = chars(&tr(&gui.lang, "title.credits", &[]));
        TitleTexts {
            version: chars(&version_line(rc_sim::demo::launch_demo())),
            credits_width: rc_text::width(gui, &credits),
            credits,
            credits_underlined: std::cell::OnceCell::new(),
            splash_width: splash.map_or(0.0, |s| rc_text::width(gui, s) as f32),
        }
    }

    /// The copyright notice as drawn: underlined under the mouse.
    fn credits(&self, hover: bool) -> &[StyledChar] {
        if !hover {
            return &self.credits;
        }
        self.credits_underlined.get_or_init(|| {
            let mut underlined = self.credits.clone();
            for c in &mut underlined {
                c.style.underlined = true;
            }
            underlined
        })
    }
}

/// Whether `m` is over the copyright notice (`width` wide), at the bottom right of the title screen.
fn over_credits(gui: &Gui, width: i32, m: (f32, f32)) -> bool {
    let (x, y) = credits_corner(gui, width);
    m.0 >= x as f32 && m.0 < (x + width) as f32 && m.1 >= y as f32 && m.1 < (y + 10) as f32
}

/// Top left corner of the copyright notice, `width` wide.
fn credits_corner(gui: &Gui, width: i32) -> (i32, i32) {
    (gui.width as i32 - width - 2, gui.height as i32 - 10)
}

enum Screen {
    Title(Title),
    Multiplayer(Box<Multiplayer>),
    Edit(Box<EditServer>),
    Direct(DirectJoin),
    /// Deletion confirmation: screen and address of the entry.
    Delete(Box<Column>, String),
    Connecting(Connect),
    /// Disconnection: title, reason, back to the list.
    Disconnected(Box<Column>, DisconnectInfo),
    /// Confirmation to open a link (report to the server): screen and address.
    Link(Box<Column>, String),
    Loading(Loading),
    /// World screens (singleplayer): own stack (`world_list.rs`).
    Solo(Box<crate::world_list::Solo>),
    /// Warnings (`notices.rs`): online play, code of conduct.
    Notice(Box<crate::notices::Notice>),
    /// Accessibility onboarding (first launch).
    Onboarding(Box<crate::notices::Onboarding>),
    /// Reconfiguration requested by the server (in a world).
    Reconfig(Box<crate::notices::Reconfig>),
    /// World refused on opening (symbolic link not allowed): "Back" leads to the title screen.
    Symlink(Box<Column>),
}

/// "Connecting" screen (§ 4.1): state and "Cancel" button.
struct Connect {
    panel: Panel,
    size: (i32, i32),
    status: &'static str,
}

const CANCEL: u32 = 1;
const TO_MENU: u32 = 1;
const REPORT_TO_SERVER: u32 = 2;
const OPEN_REPORT_DIR: u32 = 3;
const LINK_COPY: u32 = 3;

/// What the disconnect screen offers besides going back: the server's bug report link
/// and the folder of the report written by the client.
#[derive(Clone, Debug, Default)]
pub struct DisconnectInfo {
    pub bug_link: Option<String>,
    pub report: Option<std::path::PathBuf>,
}

/// World loading screen (§ 4.3): start (at `login`), chunk loading started
/// (game event 13).
pub struct Loading {
    since: Instant,
    started: bool,
    /// World ready (after event 13): instant kept once and for all.
    ready_at: Option<Instant>,
    reason: LoadReason,
    /// First loading of a singleplayer world: preparation of the integrated server (chunk map,
    /// progress bar), and smoothed progress (0.2 per tick).
    prep: Option<std::sync::Arc<rc_sim::prep::Prep>>,
    smoothed: f32,
    /// `login` received: the screen may close (before, the integrated server is preparing).
    joined: bool,
}

impl Loading {
    fn new(reason: LoadReason) -> Loading {
        Loading {
            since: Instant::now(),
            started: false,
            ready_at: None,
            reason,
            prep: None,
            smoothed: 0.0,
            joined: true,
        }
    }
}

/// Top of the loading screen text: above the chunk map if there is one
/// (radius × 2 + 3 lines), otherwise 50 above the centre.
fn loading_text_top(height: i32, map: bool) -> i32 {
    if map { height / 2 - rc_sim::prep::RADIUS * 2 - 9 * 3 } else { height / 2 - 50 }
}

/// Colour of a chunk map cell (opaque; black without status), like the game.
pub(crate) fn status_color(s: Option<rc_sim::prep::Status>) -> u32 {
    use rc_sim::prep::Status;
    0xff00_0000
        | match s {
            None => 0,
            Some(Status::Empty) => 5_526_612,
            Some(Status::StructureStarts) => 10_066_329,
            Some(Status::StructureReferences) => 6_250_897,
            Some(Status::Biomes) => 8_434_258,
            Some(Status::Terrain) => 3_159_410,
            Some(Status::Features) => 2_213_376,
            Some(Status::InitializeLight) => 13_421_772,
            Some(Status::Light) => 16_769_184,
            Some(Status::Spawn) => 15_884_384,
            Some(Status::Full) => 16_777_215,
        }
}

/// Chunk map (cells of 2 px, no margin, centred): one strip per run of cells of the same
/// colour on a row.
fn draw_chunk_map(gui: &mut Gui, prep: &rc_sim::prep::Prep) {
    use rc_sim::prep::SIDE;
    const CELL: i32 = 2;
    let total = SIDE as i32 * CELL;
    let x0 = gui.width as i32 / 2 - total / 2;
    let y0 = gui.height as i32 / 2 - total / 2;
    for z in 0..SIDE {
        let y = (y0 + z as i32 * CELL) as f32;
        let mut x = 0;
        while x < SIDE {
            let c = status_color(prep.status(x, z));
            let mut end = x + 1;
            while end < SIDE && status_color(prep.status(end, z)) == c {
                end += 1;
            }
            let (a, b) = ((x0 + x as i32 * CELL) as f32, (x0 + end as i32 * CELL) as f32);
            gui.fill(a, y, b, y + CELL as f32, c);
            x = end;
        }
    }
}

/// Loading screen background: Nether portal, End portal, or panorama.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoadReason {
    NetherPortal,
    EndPortal,
    Other,
}

impl LoadReason {
    /// Reason for a world change: other than death, the Nether then the End (left or joined).
    pub fn for_respawn(died: bool, old: &str, new: &str) -> LoadReason {
        let is = |d: &str, n: &str| d.strip_prefix("minecraft:").unwrap_or(d) == n;
        if died {
            LoadReason::Other
        } else if is(new, "the_nether") || is(old, "the_nether") {
            LoadReason::NetherPortal
        } else if is(new, "the_end") || is(old, "the_end") {
            LoadReason::EndPortal
        } else {
            LoadReason::Other
        }
    }
}

/// Maximum delay of the world loading screen.
const LOADING_MAX: std::time::Duration = std::time::Duration::from_secs(30);

/// Stack of the out-of-world screens.
pub struct Front {
    stack: Vec<Screen>,
    /// World loading that goes on without its screen, replaced by the demo welcome or a dialog.
    pub(crate) unseen_loading: Option<Loading>,
    /// It comes back if the screen that replaced it closes first.
    loading_returns: bool,
    /// Clicks to sound.
    pub clicks: u32,
    splashes: Vec<String>,
    pub username: String,
    rng: JavaRandom,
    /// World joined (otherwise: out-of-world frames, over the panorama).
    pub in_world: bool,
    /// Connection being opened (connection thread).
    pub(crate) pending: Option<crate::flow::Pending>,
    /// Disconnect reason sent by the server, waiting for the end of the session.
    pub kicked: Option<Component>,
    /// Login of the current connection finished (configuration or play): a disconnection is then
    /// a lost connection, no longer a failed one.
    pub login_finished: bool,
    /// Current connection opened by a server transfer.
    pub transfer_connection: bool,
    /// Last server joined from the local network part of the list; a transfer keeps the server it
    /// started from, hence this mark.
    pub lan_guest: bool,
    /// Current connection started by a multiplayer quick play, its network connection not open
    /// yet: a failure then carries the quick play title, like the game.
    pub quick_play_connection: bool,
    /// Launched with `host port username` (test scripts): mouse left free in the world.
    pub direct: bool,
    /// Demo (`RUSTCRAFT_MENUTEST=title`): tick of the next step.
    pub test_next: u32,
    /// Accessibility onboarding finished, option to save (`notices.rs`).
    pub onboarding_done: bool,
    /// First title screen: the account notices are inserted under it once the account is read.
    account_notices_pending: bool,
    /// Closing of a singleplayer world in progress ("Saving world…" on top).
    save: Option<Box<crate::world_list::Solo>>,
    /// Loading screen kept after the world is ready: 500 ms for a just-created
    /// singleplayer world, nothing otherwise.
    pub close_delay: std::time::Duration,
    /// Result of loading the world's pack (`resources.zip`), handed to the singleplayer screens on the tick.
    pub world_pack_result: Option<bool>,
}

impl Front {
    pub fn new(splashes: Vec<String>, username: String) -> Front {
        Front {
            stack: Vec::new(),
            unseen_loading: None,
            loading_returns: false,
            clicks: 0,
            splashes,
            username,
            rng: JavaRandom::from_entropy(),
            in_world: false,
            pending: None,
            kicked: None,
            login_finished: false,
            transfer_connection: false,
            lan_guest: false,
            quick_play_connection: false,
            direct: false,
            test_next: 60,
            onboarding_done: false,
            account_notices_pending: false,
            save: None,
            close_delay: std::time::Duration::ZERO,
            world_pack_result: None,
        }
    }

    /// Warning on top of the current screen (code of conduct: on the connection or the
    /// reconfiguration).
    pub fn open_notice(&mut self, kind: crate::notices::NoticeKind) {
        self.stack.push(Screen::Notice(Box::new(crate::notices::Notice::new(kind))));
    }

    /// Reconfiguration requested by the server (in a world): screen alone.
    pub fn open_reconfig(&mut self) {
        if !self.is_reconfiguring() {
            self.stack.clear();
            self.stack.push(Screen::Reconfig(Box::default()));
        }
    }

    /// Leaving now leaves a world: back in the configuration, the world is already gone, and what
    /// was notified since (a pack refused, say) is not of that world.
    pub fn leaves_a_world(&self) -> bool {
        self.in_world && !self.is_reconfiguring()
    }

    pub fn is_reconfiguring(&self) -> bool {
        self.stack.iter().any(|s| matches!(s, Screen::Reconfig(_)))
    }

    /// Connection screen in the foreground (a single attempt at a time).
    pub fn is_connecting(&self) -> bool {
        matches!(self.stack.last(), Some(Screen::Connecting(_)))
    }

    /// Connection screen of a closed connection removed, with what was opened over it (code of
    /// conduct): its parent is on top again.
    pub fn close_connecting(&mut self) {
        if let Some(i) = self.stack.iter().rposition(|s| matches!(s, Screen::Connecting(_))) {
            self.stack.truncate(i);
        }
    }

    pub fn open_connecting(&mut self) {
        self.kicked = None;
        self.stack.push(Screen::Connecting(Connect {
            panel: Panel::default(),
            size: (-1, -1),
            status: "connect.connecting",
        }));
    }

    /// State shown by the connection screen (`connect.joining`…).
    pub fn set_status(&mut self, key: &'static str) {
        if let Some(Screen::Connecting(c)) = self.stack.last_mut() {
            c.status = key;
        }
    }

    /// Title of the disconnect screen by connection phase, like the game: opening the connection
    /// or logging in, a failed connection ("after transfer" for a connection opened by a server
    /// transfer, the quick play title while a quick play's network connection is not open yet);
    /// once logged in (configuration, then play), a lost connection.
    pub fn disconnect_title(&self) -> &'static str {
        if self.in_world || self.login_finished {
            "disconnect.lost"
        } else if self.transfer_connection {
            "connect.failed.transfer"
        } else if self.quick_play_connection {
            "quickplay.error.title"
        } else {
            "connect.failed"
        }
    }

    /// The network connection is open (login under way): a refusal from now on is a failed
    /// connection, even for a quick play (the game's login step names it so).
    pub fn connection_opened(&mut self) {
        self.quick_play_connection = false;
    }

    /// End of connection or session: disconnect screen above the server list
    /// (itself above the title screen). `title`: from [`Front::disconnect_title`].
    /// `solo`: integrated server session, whose parent screen is the title screen (not the
    /// server list).
    pub fn disconnected(
        &mut self,
        o: &Options,
        lang: &rc_text::Lang,
        title: &str,
        reason: Component,
        solo: bool,
        info: DisconnectInfo,
    ) {
        self.in_world = false;
        self.pending = None;
        // Multiplayer refused by the launcher or the account: a `gui.toTitle` button leading to a new
        // title screen whatever the session, even from a connection screen, like the game.
        let to_title = !rc_client::session::allows_multiplayer();
        self.disconnect_parent(o, solo, to_title);
        // Game order: report to the server, open the report folder, back.
        let mut buttons = Vec::new();
        if info.bug_link.is_some() {
            buttons.push((REPORT_TO_SERVER, tr(lang, "gui.report_to_server", &[]), 200));
        }
        if info.report.is_some() {
            buttons.push((OPEN_REPORT_DIR, tr(lang, "gui.open_report_dir", &[]), 200));
        }
        buttons.push((TO_MENU, tr(lang, if to_title { "gui.toTitle" } else { "gui.toMenu" }, &[]), 200));
        let col = Column::new(Component::text(tr(lang, title, &[])), reason, buttons, 10, 2).stacked();
        self.stack.push(Screen::Disconnected(Box::new(col), info));
    }

    /// Screen under the disconnect screen: the title screen when multiplayer is refused
    /// (`to_title`) or for the integrated server, otherwise the parent of the connection screen,
    /// otherwise the server list.
    fn disconnect_parent(&mut self, o: &Options, solo: bool, to_title: bool) {
        if to_title {
            self.open_title(o, false);
        } else if self.is_connecting() {
            self.stack.pop();
        } else if solo {
            self.open_title(o, false);
        } else {
            self.back_to_list(o);
        }
    }

    /// Singleplayer quick launch to a missing world: error screen whose button leads to the
    /// world list (above the title screen), like the game.
    pub fn quick_play_error(&mut self, o: &Options, lang: &rc_text::Lang, data: std::sync::Arc<rc_data::VersionData>) {
        self.open_title(o, false);
        self.open_solo(data);
        let col = Column::new(
            Component::text(tr(lang, "quickplay.error.title", &[])),
            Component::translate("quickplay.error.invalid_identifier", Vec::new()),
            vec![(TO_MENU, tr(lang, "gui.toWorld", &[]), 200)],
            10,
            2,
        )
        .stacked();
        self.stack.push(Screen::Disconnected(Box::new(col), DisconnectInfo::default()));
    }

    /// World refused on opening (symbolic link not allowed): warning alone, whose
    /// back leads to the title screen, like the game.
    pub fn symlink_world(&mut self, lang: &rc_text::Lang) {
        self.stack.clear();
        self.stack.push(Screen::Symlink(Box::new(crate::symlink_notice::column(lang, true))));
    }

    /// Back out of the world: server list above the title screen.
    pub fn back_to_list(&mut self, o: &Options) {
        self.in_world = false;
        self.open_title(o, false);
        self.open_multiplayer();
    }

    /// Transfer, the connection left being closed: the new one opens over the screen the first was
    /// started from, which a cancellation or a failure goes back to. Out of a world, it is still
    /// there; the screens of a world (loading, reconfiguration, none) replaced it: server list.
    pub fn ensure_parent(&mut self, o: &Options) {
        if !matches!(self.stack.first(), Some(Screen::Title(_))) {
            self.back_to_list(o);
        }
    }

    /// Opening a singleplayer world: loading screen right away (no connection screen),
    /// with the integrated server's preparation; the out-of-world stack is left.
    pub fn open_solo_loading(&mut self, prep: std::sync::Arc<rc_sim::prep::Prep>) {
        self.kicked = None;
        self.login_finished = false;
        self.transfer_connection = false;
        self.quick_play_connection = false;
        self.stack.clear();
        let mut l = Loading::new(LoadReason::Other);
        l.prep = Some(prep);
        l.joined = false;
        self.stack.push(Screen::Loading(l));
    }

    /// Entering the world (`login`): loading screen alone; the out-of-world stack is left.
    /// The singleplayer one, already open, is kept (map and bar), its delay starts from here.
    pub fn enter_world(&mut self) {
        self.in_world = true;
        self.pending = None;
        let solo = match self.stack.pop() {
            Some(Screen::Loading(l)) if !l.joined => Some(l),
            _ => None,
        };
        self.stack.clear();
        let mut l = solo.unwrap_or_else(|| Loading::new(LoadReason::Other));
        l.joined = true;
        l.since = Instant::now();
        self.unseen_loading = None;
        self.stack.push(Screen::Loading(l));
    }

    /// Another screen takes the place of the loading screen (welcome of the demo, dialog): the loading
    /// goes on unseen, the server hears of its end as usual ([`Self::loading_done`]). `returns`: it
    /// comes back if that screen closes first (dialog, not the welcome).
    pub fn leave_loading(&mut self, returns: bool) {
        self.loading_returns &= returns;
        if matches!(self.stack.last(), Some(Screen::Loading(l)) if l.joined)
            && let Some(Screen::Loading(l)) = self.stack.pop()
        {
            self.unseen_loading = Some(l);
            self.loading_returns = returns;
        }
    }

    /// The dialog that replaced the loading screen closes: back to this one if the loading still runs.
    /// True if it is shown again.
    pub fn back_to_loading(&mut self) -> bool {
        if !self.loading_returns {
            return false;
        }
        let Some(l) = self.unseen_loading.take() else { return false };
        self.stack.push(Screen::Loading(l));
        true
    }

    /// Loading in progress, on screen or not.
    fn loading_mut(&mut self) -> Option<&mut Loading> {
        match self.stack.last_mut() {
            Some(Screen::Loading(l)) => Some(l),
            _ => self.unseen_loading.as_mut(),
        }
    }

    /// Loading screen tick: smoothed progress of the integrated server (0.2 per tick).
    pub fn loading_tick(&mut self) {
        if let Some(Screen::Loading(l)) = self.stack.last_mut()
            && let Some(p) = &l.prep
        {
            l.smoothed += (p.progress() - l.smoothed) * 0.2;
        }
    }

    /// Respawn packet: loading screen (Nether or End portal background depending on
    /// the dimensions left and joined, except death), or a simple background change if it is already there.
    pub fn respawn_loading(&mut self, reason: LoadReason) {
        if rc_data::env_flag!("RUSTCRAFT_LOADLOG") {
            eprintln!("loading: respawn, background {reason:?}");
        }
        // Respawn: text only (the preparation tracking is only for the first loading).
        if let Some(Screen::Loading(l)) = self.stack.last_mut() {
            *l = Loading::new(reason);
            return;
        }
        self.stack.clear();
        self.unseen_loading = None;
        self.stack.push(Screen::Loading(Loading::new(reason)));
    }

    /// Game event 13: chunk loading started.
    pub fn chunks_started(&mut self) {
        if let Some(l) = self.loading_mut() {
            l.started = true;
        }
    }

    /// End of the loading screen (§ 4.3): after event 13, player's world ready
    /// (`ready`: camera section meshed and visible, camera outside the world height,
    /// spectator or dead) or 30 s spent since the login or the respawn, instant kept, then
    /// `close_delay` more. Without event 13 the screen stays, however long, like the game.
    /// Returns true if the world is loaded (screen closed, or absent and `ready`).
    pub fn loading_done(&mut self, ready: bool) -> bool {
        self.loading_done_at(ready, Instant::now())
    }

    /// [`Self::loading_done`] at the instant `now` (the tests give it).
    fn loading_done_at(&mut self, ready: bool, now: Instant) -> bool {
        let delay = self.close_delay;
        match self.loading_mut() {
            Some(l) => {
                // `RUSTCRAFT_LOADHOLD=<ms>`: loading screen kept at least this long (captures).
                static HOLD: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
                let hold = *HOLD.get_or_init(|| {
                    let ms = rc_data::env_str!("RUSTCRAFT_LOADHOLD").and_then(|v| v.parse().ok()).unwrap_or(0);
                    std::time::Duration::from_millis(ms)
                });
                if !l.joined {
                    return false;
                }
                let open_for = now.saturating_duration_since(l.since);
                if l.started && l.ready_at.is_none() && (ready || open_for > LOADING_MAX) {
                    l.ready_at = Some(now);
                }
                let shown = l.ready_at.is_some_and(|t| now.saturating_duration_since(t) >= delay);
                let done = shown && open_for >= hold;
                if done && rc_data::env_flag!("RUSTCRAFT_LOADLOG") {
                    eprintln!("loading: finished after {open_for:?} (13 received: {})", l.started);
                }
                if done {
                    if self.unseen_loading.take().is_none() {
                        self.stack.pop();
                    }
                    // Delay of a new world: first loading only (respawns without delay).
                    self.close_delay = std::time::Duration::ZERO;
                }
                done
            }
            None => ready,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.stack.is_empty() || self.save.is_some()
    }

    /// A notification sent now would be lost: hidden by a screen of the world (terrain loading), or by the one that a
    /// connection or a world being prepared is about to open.
    pub(crate) fn covers_notifications(&self) -> bool {
        let leads_to_world = |s: &Screen| matches!(s, Screen::Connecting(_) | Screen::Loading(_));
        self.in_world && self.is_open() || self.stack.iter().any(leads_to_world)
    }

    /// The top screen gives way to one opened over it (F3+F6): the title screen and those Escape
    /// closes, neither the questions nor the waits.
    pub fn gives_way(&self) -> bool {
        let gives_way = match self.stack.last() {
            Some(Screen::Title(_)) => !self.title_waits_for_account(),
            Some(Screen::Multiplayer(_) | Screen::Edit(_) | Screen::Direct(_) | Screen::Onboarding(_)) => true,
            Some(Screen::Symlink(_)) => true,
            Some(Screen::Notice(n)) => n.kind == crate::notices::NoticeKind::Multiplayer,
            Some(Screen::Solo(s)) => s.gives_way(),
            _ => false,
        };
        gives_way && self.save.is_none()
    }

    /// Whether the panorama shows under the top screen: always, except on a loading screen through
    /// a portal, whose opaque background covers it (its 24 MB are then not loaded for nothing;
    /// `RUSTCRAFT_OPT_PORTAL_NO_PANORAMA=0`: loaded, the old path).
    pub fn shows_panorama(&self) -> bool {
        let covered = matches!(self.stack.last(), Some(Screen::Loading(l)) if l.reason != LoadReason::Other);
        self.is_open() && !(covered && self.save.is_none() && rc_data::opt_switch!("RUSTCRAFT_OPT_PORTAL_NO_PANORAMA"))
    }

    /// Title screen alone (at startup or on return from a server); `fading`: opening fade.
    pub fn open_title(&mut self, o: &Options, fading: bool) {
        let splash = if o.b("hideSplashTexts") {
            None
        } else {
            pick_splash(&self.splashes, day_month(), &self.username, &mut self.rng)
        };
        let minceraft = self.rng.next_float() < 1.0e-4;
        // First launch: accessibility onboarding before the title screen.
        let onboarding = fading && o.b("onboardAccessibility");
        self.stack.clear();
        self.stack.push(Screen::Title(Title {
            panel: Panel::default(),
            size: (-1, -1),
            built_for: None,
            account_read: false,
            splash: splash.map(|s| widgets::chars(&s)),
            texts: Kept::default(),
            keep_texts: rc_data::opt_switch!("RUSTCRAFT_OPT_TITLE_TEXT_CACHE"),
            minceraft,
            fading,
            fade_start: None,
            keep_logo: onboarding,
        }));
        if onboarding {
            self.stack.push(Screen::Onboarding(Box::default()));
        }
        // The game shows the account notices between the welcome and its first title screen.
        self.account_notices_pending = fading;
    }

    /// Account notices of the first title screen, once the account readings are in (never waits):
    /// each one a trusted link confirmation to the moderation help, stacked right above the title
    /// screen so that they follow the accessibility welcome in the game's order.
    fn insert_account_notices(&mut self, lang: &rc_text::Lang) {
        if !self.account_notices_pending {
            return;
        }
        let Some(notices) = rc_client::session::account_notices_now() else { return };
        self.account_notices_pending = false;
        let now_ms = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64);
        self.stack_account_notices(lang, crate::notices::account_notice_texts(&notices, now_ms));
    }

    /// The startup screens shown before the game's first title screen are closed (accessibility
    /// welcome, account notices): a quick play then takes the title screen's place, like the game.
    pub fn startup_screens_done(&self) -> bool {
        let startup_screen = |s: &Screen| match s {
            Screen::Onboarding(_) => true,
            Screen::Link(_, url) => url == crate::notices::SUSPENSION_HELP,
            _ => false,
        };
        !self.account_notices_pending && !self.stack.iter().any(startup_screen)
    }

    /// First title screen on top while the account readings are pending: it takes no input, so
    /// nothing opens over it before the notices that the game shows ahead of it (the game holds its
    /// whole startup on these readings).
    fn title_waits_for_account(&self) -> bool {
        self.account_notices_pending && matches!(self.stack.last(), Some(Screen::Title(_)))
    }

    fn stack_account_notices(&mut self, lang: &rc_text::Lang, texts: Vec<(Component, Component)>) {
        let Some(Screen::Title(title)) = self.stack.first_mut() else { return };
        if !texts.is_empty() {
            // The game opens its title screen after the notices: its fade starts once they close.
            title.fading = true;
            title.fade_start = None;
        }
        let t = |k: &str| tr(lang, k, &[]);
        // Each one inserted right above the title screen, under the previous ones: the first
        // notice stays the nearest to the top, shown first.
        for (title, message) in texts {
            let buttons =
                vec![(YES, t("chat.link.open"), 100), (LINK_COPY, t("chat.copy"), 100), (NO, t("gui.acknowledge"), 100)];
            let col = Column::new(title, message, buttons, 8, 16);
            self.stack.insert(1, Screen::Link(Box::new(col), crate::notices::SUSPENSION_HELP.to_owned()));
        }
    }

    /// Multiplayer screen on top of the title screen (list from `servers.dat`).
    pub fn open_multiplayer(&mut self) {
        if !matches!(self.stack.last(), Some(Screen::Multiplayer(_))) {
            self.stack.push(Screen::Multiplayer(Box::new(Multiplayer::new(crate::servers::game_dir()))));
        }
    }

    fn layout(&mut self, gui: &Gui) {
        let size = (gui.width as i32, gui.height as i32);
        let Some(top) = self.stack.last_mut() else { return };
        match top {
            Screen::Title(t) => {
                let account_read = t.account_read || rc_client::session::account_read();
                t.layout(gui, size, account_read, rc_client::session::multiplayer_disabled_reason);
            }
            Screen::Multiplayer(m) => m.layout(gui),
            Screen::Edit(e) => e.layout(gui),
            Screen::Direct(d) => d.layout(gui),
            Screen::Delete(c, _) | Screen::Disconnected(c, _) | Screen::Link(c, _) | Screen::Symlink(c) => {
                c.layout(gui)
            }
            Screen::Connecting(c) if c.size != size => {
                c.size = size;
                let cancel = tr(&gui.lang, "gui.cancel", &[]);
                c.panel = Panel::new(vec![Widget::button(CANCEL, size.0 / 2 - 100, size.1 / 4 + 132, 200, &cancel)]);
            }
            Screen::Connecting(_) | Screen::Loading(_) => {}
            Screen::Solo(_) => {}
            Screen::Notice(n) => n.layout(gui),
            Screen::Onboarding(n) => n.layout(gui),
            Screen::Reconfig(n) => n.layout(gui),
        }
    }

    fn panel(&mut self) -> Option<&mut Panel> {
        Some(match self.stack.last_mut()? {
            Screen::Title(t) => &mut t.panel,
            Screen::Multiplayer(m) => &mut m.panel,
            Screen::Edit(e) => &mut e.panel,
            Screen::Direct(d) => &mut d.panel,
            Screen::Delete(c, _) | Screen::Disconnected(c, _) | Screen::Link(c, _) | Screen::Symlink(c) => &mut c.panel,
            Screen::Connecting(c) => &mut c.panel,
            Screen::Loading(_) => return None,
            Screen::Solo(s) => return s.panel_mut(),
            Screen::Notice(n) => &mut n.panel,
            Screen::Onboarding(n) => &mut n.panel,
            Screen::Reconfig(n) => &mut n.panel,
        })
    }

    fn multiplayer(&mut self) -> Option<&mut Multiplayer> {
        self.stack.iter_mut().rev().find_map(|s| match s {
            Screen::Multiplayer(m) => Some(&mut **m),
            _ => None,
        })
    }

    /// Events of the components of the top screen; `escape`: Escape not used.
    fn handle(&mut self, gui: &Gui, o: &mut Options, events: Vec<Event>, escape: bool) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(top) = self.stack.last_mut() else { return out };
        match top {
            Screen::Title(_) => {
                for e in events {
                    match e {
                        // First time: online play warning (`skipMultiplayerWarning`).
                        Event::Press(MULTIPLAYER) if !o.b("skipMultiplayerWarning") => {
                            self.open_notice(crate::notices::NoticeKind::Multiplayer);
                        }
                        Event::Press(MULTIPLAYER) => self.open_multiplayer(),
                        Event::Press(SINGLEPLAYER) => out.push(Action::Singleplayer),
                        Event::Press(PLAY_DEMO) => out.push(Action::PlayDemo),
                        Event::Press(RESET_DEMO) => out.push(Action::ResetDemo),
                        Event::Press(OPTIONS) => out.push(Action::Menu(vec![menus::Id::Options])),
                        Event::Press(LANGUAGE) => out.push(Action::Menu(vec![menus::Id::Options, menus::Id::Language])),
                        Event::Press(ACCESSIBILITY) => {
                            out.push(Action::Menu(vec![menus::Id::Options, menus::Id::Accessibility]))
                        }
                        Event::Press(QUIT) => out.push(Action::Quit),
                        Event::Press(CREDITS) => out.push(Action::Menu(vec![menus::Id::Credits])),
                        _ => {}
                    }
                }
            }
            Screen::Multiplayer(_) => unreachable!("list: `mp_outs`"),
            Screen::Edit(e) => {
                let r = if escape { Some(EditOut::Cancel) } else { e.handle(gui, events) };
                if let Some(r) = r {
                    let Some(Screen::Edit(e)) = self.stack.pop() else { return out };
                    if let (EditOut::Done(new), Some(m)) = (r, self.multiplayer()) {
                        match &e.original {
                            Some(old) => m.replace(old, new),
                            None => m.add(new),
                        }
                    }
                }
            }
            Screen::Direct(d) => {
                let r = if escape { Some(false) } else { d.handle(events) };
                if let Some(join) = r {
                    // On closing, the input becomes `lastServer` (options saved).
                    let ip = d.value();
                    o.set("lastServer", crate::options::Val::S(ip.clone()));
                    out.push(Action::SaveOptions);
                    self.stack.pop();
                    if join && let Some(m) = self.multiplayer() {
                        out.push(Action::Connect(m.direct_entry(&ip, &gui.lang)));
                    }
                }
            }
            // Escape inactive on these screens.
            Screen::Connecting(_) => {
                if events.contains(&Event::Press(CANCEL)) {
                    self.stack.pop();
                    out.push(Action::CancelConnect);
                }
            }
            Screen::Disconnected(_, info) => {
                if events.contains(&Event::Press(TO_MENU)) {
                    self.stack.pop();
                } else if events.contains(&Event::Press(REPORT_TO_SERVER)) {
                    if let Some(url) = info.bug_link.clone() {
                        let t = |k: &str| tr(&gui.lang, k, &[]);
                        let col = Column::new(
                            Component::text(t("chat.link.confirm")),
                            Component::text(url.clone()),
                            vec![(YES, t("gui.yes"), 100), (LINK_COPY, t("chat.copy"), 100), (NO, t("gui.no"), 100)],
                            8,
                            16,
                        )
                        .with_warning(Component::translate("chat.link.warning", Vec::new()));
                        self.stack.push(Screen::Link(Box::new(col), url));
                    }
                } else if events.contains(&Event::Press(OPEN_REPORT_DIR))
                    && let Some(dir) = info.report.as_deref().and_then(std::path::Path::parent)
                {
                    crate::links::open_dir(dir);
                }
            }
            Screen::Link(_, url) => {
                let url = url.clone();
                let yes = events.contains(&Event::Press(YES));
                let copy = events.contains(&Event::Press(LINK_COPY));
                if yes || copy || escape || events.contains(&Event::Press(NO)) {
                    self.stack.pop();
                    if yes {
                        crate::links::open_url(&url);
                    } else if copy {
                        crate::links::set_clipboard(&url);
                    }
                }
            }
            Screen::Loading(_) => {}
            Screen::Solo(_) => {}
            Screen::Symlink(_) => {
                if crate::symlink_notice::handle(&events, escape) {
                    self.open_title(o, false);
                }
            }
            Screen::Notice(n) => {
                let answer = if escape { n.escape() } else { n.handle(&events) };
                if let Some((accepted, checked)) = answer {
                    let kind = n.kind.clone();
                    self.stack.pop();
                    match kind {
                        crate::notices::NoticeKind::Multiplayer => {
                            if accepted {
                                if checked {
                                    o.set("skipMultiplayerWarning", crate::options::Val::B(true));
                                    out.push(Action::SaveOptions);
                                }
                                self.open_multiplayer();
                            }
                        }
                        crate::notices::NoticeKind::Conduct(text) => {
                            out.push(Action::Conduct { accepted, remember: checked, text });
                        }
                    }
                }
            }
            Screen::Onboarding(n) => match n.handle(o, &events, escape) {
                Some(crate::notices::OnboardOut::Menu(ids)) => out.push(Action::Menu(ids)),
                Some(crate::notices::OnboardOut::Narrator) => out.extend([Action::Narrator, Action::SaveOptions]),
                None => {}
            },
            Screen::Reconfig(n) => {
                if n.wants_disconnect(&events) {
                    out.push(Action::LeaveServer);
                }
            }
            Screen::Delete(_, ip) => {
                let ip = ip.clone();
                let yes = events.contains(&Event::Press(YES));
                if yes || escape || events.contains(&Event::Press(NO)) {
                    self.stack.pop();
                    if yes && let Some(m) = self.multiplayer() {
                        m.remove(&ip);
                    }
                }
            }
        }
        self.take_clicks();
        out
    }

    fn take_clicks(&mut self) {
        if let Some(p) = self.panel() {
            let c = std::mem::take(&mut p.clicks);
            self.clicks += c;
        }
    }

    /// Requests of the server list.
    fn mp_outs(&mut self, gui: &Gui, o: &Options, outs: Vec<MpOut>) -> Vec<Action> {
        self.take_clicks();
        let mut out = Vec::new();
        for r in outs {
            match r {
                MpOut::Join(e) => out.push(Action::Connect(e)),
                MpOut::Add => {
                    let name = tr(&gui.lang, "selectServer.defaultName", &[]);
                    self.stack.push(Screen::Edit(Box::new(EditServer::new(None, name))));
                }
                MpOut::Edit(e) => self.stack.push(Screen::Edit(Box::new(EditServer::new(Some(e), String::new())))),
                MpOut::Direct => self.open_direct(o),
                MpOut::Delete(ip) => {
                    let name = self.multiplayer().map(|m| m.name_of(&ip)).unwrap_or_default();
                    let t = |k: &str| tr(&gui.lang, k, &[]);
                    let col = Column::new(
                        Component::text(t("selectServer.deleteQuestion")),
                        Component::text(tr(&gui.lang, "selectServer.deleteWarning", &[name])),
                        vec![(YES, t("selectServer.deleteButton"), 150), (NO, t("gui.cancel"), 150)],
                        8,
                        16,
                    );
                    self.stack.push(Screen::Delete(Box::new(col), ip));
                }
                MpOut::Back => {
                    self.stack.pop();
                }
            }
        }
        out
    }

    /// World screens ("Singleplayer") above the title screen.
    pub fn open_solo(&mut self, data: std::sync::Arc<rc_data::VersionData>) {
        self.stack.push(Screen::Solo(Box::new(crate::world_list::Solo::new(data))));
    }

    /// Closing of the singleplayer world: "Saving world…" on top of everything until the
    /// writing is done and the lock released.
    pub fn begin_save(&mut self, data: std::sync::Arc<rc_data::VersionData>, h: rc_sim::Handle) {
        self.save = Some(Box::new(crate::world_list::Solo::saving(data, h)));
    }

    /// Closing the game: save in progress awaited.
    pub fn finish_save(&mut self) {
        if let Some(mut s) = self.save.take() {
            s.finish_save();
        }
    }

    /// What the background jobs of the out-of-world screens finished since the last call (world
    /// opening steps, creation, copy, closing, account readings). Nothing here counts time: it may
    /// be called on every frame, and never waits.
    pub fn poll(&mut self, gui: &Gui) -> Vec<Action> {
        if let Some(s) = &mut self.save {
            let outs = s.tick(&gui.lang);
            if outs.iter().any(|o| matches!(o, crate::world_list::Out::Back)) {
                self.save = None;
            }
            return Vec::new();
        }
        self.insert_account_notices(&gui.lang);
        let outs = match self.stack.last_mut() {
            Some(Screen::Multiplayer(m)) => {
                return m.worlds_found(gui).into_iter().map(Action::Say).collect();
            }
            Some(Screen::Solo(s)) => {
                let mut outs = match self.world_pack_result.take() {
                    Some(ok) => s.world_pack_done(gui, ok),
                    None => Vec::new(),
                };
                outs.extend(s.tick(&gui.lang));
                outs
            }
            _ => return Vec::new(),
        };
        self.solo_outs(outs)
    }

    /// Requests of the singleplayer stack.
    fn solo_outs(&mut self, outs: Vec<crate::world_list::Out>) -> Vec<Action> {
        let mut out = Vec::new();
        for o in outs {
            match o {
                crate::world_list::Out::Back => {
                    if matches!(self.stack.last(), Some(Screen::Solo(_))) {
                        self.stack.pop();
                    }
                    // Back on top, the title screen is laid out again like the game's (the demo
                    // world may have been created or deleted meanwhile).
                    if let Some(Screen::Title(t)) = self.stack.last_mut() {
                        t.size = (-1, -1);
                    }
                }
                crate::world_list::Out::Open(dir, opening) => {
                    if matches!(self.stack.last(), Some(Screen::Solo(_))) {
                        self.stack.pop();
                    }
                    out.push(Action::OpenWorld(dir, opening));
                }
                crate::world_list::Out::Toast(b) => out.push(Action::Toast(b)),
                crate::world_list::Out::WorldPack(p) => out.push(Action::WorldPack(p)),
                crate::world_list::Out::DropWorldPack => out.push(Action::DropWorldPack),
            }
        }
        out
    }

    /// Direct opening of a world (quick launch): same steps as from the list
    /// (copy of the experimental settings, world pack, disk space), a cancel goes back to
    /// the title screen like the game.
    pub fn open_solo_world(&mut self, gui: &Gui, data: std::sync::Arc<rc_data::VersionData>, dir: std::path::PathBuf) -> Vec<Action> {
        let (s, outs) = crate::world_list::Solo::opening(&gui.lang, data, dir);
        self.stack.push(Screen::Solo(Box::new(s)));
        self.solo_outs(outs)
    }

    /// "Play Demo": the demo world opened like a world of the list, created first when absent.
    pub fn play_demo(&mut self, gui: &Gui, data: std::sync::Arc<rc_data::VersionData>) -> Vec<Action> {
        let dir = crate::world_list::demo_world_dir();
        if crate::world_list::demo_world_present(&dir) {
            return self.open_solo_world(gui, data, dir);
        }
        let s = crate::world_list::Solo::creating_demo(&gui.lang, data, dir);
        self.stack.push(Screen::Solo(Box::new(s)));
        Vec::new()
    }

    /// Files dropped on the window: to the world screens on top (data packs of a creation).
    pub fn files_dropped(&mut self, gui: &Gui, files: Vec<std::path::PathBuf>) {
        if let Some(Screen::Solo(s)) = self.stack.last_mut() {
            s.files_dropped(gui, files);
        }
    }

    /// "Reset Demo": deletion of the demo world, confirmed first.
    pub fn reset_demo(&mut self, gui: &Gui, data: std::sync::Arc<rc_data::VersionData>) {
        let dir = crate::world_list::demo_world_dir();
        let s = crate::world_list::Solo::resetting_demo(&gui.lang, data, dir);
        self.stack.push(Screen::Solo(Box::new(s)));
    }

    /// "Direct connection" screen, prefilled with `lastServer`.
    pub fn open_direct(&mut self, o: &Options) {
        self.stack.push(Screen::Direct(DirectJoin::new(o.s("lastServer"))));
    }

    fn input(&mut self, gui: &Gui, o: &mut Options, i: Input<'_>) -> Vec<Action> {
        // "Saving world…": no input.
        if self.save.is_some() || self.title_waits_for_account() {
            return Vec::new();
        }
        self.layout(gui);
        if let Some(Screen::Solo(s)) = self.stack.last_mut() {
            use crate::world_list::In;
            let si = match i {
                Input::Motion(m) => In::Motion(m),
                Input::Press(m, b, sh) => In::Press(m, b, sh),
                Input::Release => In::Release,
                Input::Wheel(m, dy) => In::Wheel(m, dy),
                Input::Key(k, mods) => In::Key(k, mods),
                Input::Typed(t) => In::Typed(t),
            };
            let outs = s.input(gui, &si);
            self.take_clicks();
            return self.solo_outs(outs);
        }
        if let Some(Screen::Multiplayer(m)) = self.stack.last_mut() {
            let outs = match i {
                Input::Motion(p) => m.motion(p),
                Input::Press(p, b, s) => m.press(p, b, s),
                Input::Release => m.release(),
                Input::Wheel(p, dy) => m.wheel(p, dy),
                Input::Key(k, mods) => m.key(k, mods),
                Input::Typed(_) => Vec::new(),
            };
            return self.mp_outs(gui, o, outs);
        }
        // Direct connection: Enter in the field joins.
        if let (Some(Screen::Direct(d)), Input::Key(k, _)) = (self.stack.last(), &i)
            && d.key_confirms(*k)
        {
            return self.handle(gui, o, vec![Event::Press(crate::server_list::DIRECT_SELECT)], false);
        }
        let mut ev = Vec::new();
        let Some(p) = self.panel() else { return Vec::new() };
        let mut escape = false;
        match i {
            Input::Motion(m) => p.motion(m, &mut ev),
            Input::Press(m, b, s) => p.press(m, b, s, &mut ev),
            Input::Release => p.release(&mut ev),
            Input::Wheel(m, dy) => p.wheel(m, dy, &mut ev),
            Input::Key(k, mods) => {
                let used = p.key(k, mods, &mut ev);
                escape = !used && k == KeyCode::Escape;
            }
            Input::Typed(s) => p.typed(s, &mut ev),
        }
        // Escape closes neither the title screen nor the connection ones.
        let escape = escape
            && !matches!(
                self.stack.last(),
                Some(Screen::Title(_) | Screen::Connecting(_) | Screen::Disconnected(..) | Screen::Loading(_))
            );
        self.handle(gui, o, ev, escape)
    }

    pub fn motion(&mut self, gui: &Gui, o: &mut Options, m: (f32, f32)) -> Vec<Action> {
        self.input(gui, o, Input::Motion(m))
    }

    pub fn press(&mut self, gui: &Gui, o: &mut Options, m: (f32, f32), button: u8, shift: bool) -> Vec<Action> {
        self.input(gui, o, Input::Press(m, button, shift))
    }

    pub fn release(&mut self, gui: &Gui, o: &mut Options) -> Vec<Action> {
        self.input(gui, o, Input::Release)
    }

    pub fn wheel(&mut self, gui: &Gui, o: &mut Options, m: (f32, f32), dy: f64) -> Vec<Action> {
        self.input(gui, o, Input::Wheel(m, dy))
    }

    pub fn key(&mut self, gui: &Gui, o: &mut Options, k: KeyCode, mods: ModifiersState) -> Vec<Action> {
        self.input(gui, o, Input::Key(k, mods))
    }

    pub fn typed(&mut self, gui: &Gui, o: &mut Options, s: &str) -> Vec<Action> {
        self.input(gui, o, Input::Typed(s))
    }

    /// Drawing of the top screen (the panorama is already drawn by the renderer).
    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>, time: f64) {
        if let Some(s) = &mut self.save {
            s.draw(gui, q, o, mouse, time);
            return;
        }
        self.layout(gui);
        let Some(top) = self.stack.last_mut() else { return };
        match top {
            Screen::Title(t) => draw_title(t, gui, q, mouse, time),
            Screen::Multiplayer(m) => m.draw(gui, q, o, mouse, time),
            Screen::Edit(e) => e.draw(gui, q, o, mouse, time),
            Screen::Direct(d) => d.draw(gui, q, o, mouse, time),
            Screen::Delete(c, _) | Screen::Disconnected(c, _) | Screen::Link(c, _) | Screen::Symlink(c) => {
                c.draw(gui, q, o, mouse, time)
            }
            Screen::Connecting(c) => {
                gui.next_layer();
                widgets::menu_background(gui, o.i("menuBackgroundBlurriness"), false);
                gui.next_layer();
                let status = gui.translated(c.status);
                widgets::centered(gui, q, &status, gui.width as i32 / 2, gui.height as i32 / 2 - 50, 0xffff_ffff);
                c.panel.draw(gui, q, mouse, time);
            }
            Screen::Solo(s) => s.draw(gui, q, o, mouse, time),
            Screen::Notice(n) => n.draw(gui, q, o, mouse, time),
            Screen::Reconfig(n) => n.draw(gui, q, o, mouse, time),
            Screen::Onboarding(n) => {
                n.draw(gui, q, o, mouse, time);
                if n.finished() {
                    self.stack.pop();
                    self.onboarding_done = true;
                }
            }
            Screen::Loading(l) => {
                gui.next_layer();
                let (w, h) = (gui.width, gui.height);
                match l.reason {
                    LoadReason::NetherPortal => {
                        // Portal texture stretched over the whole screen, animated (one image per
                        // tick); a pack's may have fewer images than the game's 32, or a single one.
                        let images = portal_frames().iter().take_while(|n| gui.has_sprite(n)).count();
                        let frame = ((time * 20.0) as usize) % images.max(1);
                        // Written without blending: solid colours despite the texture's alpha.
                        gui.stratum(crate::gui::Blend::Opaque);
                        gui.sprite(&portal_frames()[frame], 0.0, 0.0, w, h, 0xffff_ffff);
                        gui.stratum(crate::gui::Blend::Normal);
                    }
                    LoadReason::EndPortal => end_portal_background(gui),
                    LoadReason::Other => widgets::menu_background(gui, o.i("menuBackgroundBlurriness"), false),
                }
                gui.next_layer();
                let top = loading_text_top(gui.height as i32, l.prep.is_some());
                if let Some(p) = &l.prep {
                    draw_chunk_map(gui, p);
                }
                let text = gui.translated("multiplayer.downloadingTerrain");
                widgets::centered(gui, q, &text, gui.width as i32 / 2, top, 0xffff_ffff);
                // Integrated server progress bar (200 × 2, black background, green part).
                if l.prep.as_ref().is_some_and(|p| p.has_progress()) {
                    let (x, y) = ((gui.width as i32 / 2 - 100) as f32, (top + 9 + 3) as f32);
                    gui.fill(x, y, x + 200.0, y + 2.0, 0xff00_0000);
                    let part = (l.smoothed * 200.0 + 0.5).floor();
                    gui.fill(x, y, x + part, y + 2.0, 0xff00_ff00);
                }
            }
        }
        self.take_clicks();
    }
}

/// Input forwarded to the top screen.
enum Input<'a> {
    Motion((f32, f32)),
    Press((f32, f32), u8, bool),
    Release,
    Wheel((f32, f32), f64),
    Key(KeyCode, ModifiersState),
    Typed(&'a str),
}

/// Loading screen background to or from the End: same computation as the game's portal (End
/// sky and fifteen layers of the portal texture), frozen because game time is zero
/// during the loading.
fn end_portal_background(gui: &mut Gui) {
    let (w, h) = (gui.width, gui.height);
    gui.end_portal(0.0, 0.0, w, h);
}

/// Sprite names of the 32 images of the portal loading background (image 0: the texture's own
/// name), built once rather than on every frame.
pub(crate) fn portal_frames() -> &'static [String; 32] {
    static NAMES: std::sync::OnceLock<[String; 32]> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        std::array::from_fn(|frame| match frame {
            0 => "tex/block/nether_portal".to_owned(),
            _ => format!("tex/block/nether_portal#{frame}"),
        })
    })
}

/// Friends button of the title screen, first of the three icons under the buttons: same rule as
/// the pause menu (greyed without a tooltip as long as the friends list is unavailable).
fn title_friends(m: &dyn rc_text::Metrics, t: &dyn Fn(&str) -> String, (w, h): (i32, i32), available: bool) -> Widget {
    let x = w / 2 - (3 * 20 + 2 * 4) / 2;
    crate::menus::friends_button(m, t, FRIENDS, (x, h / 4 + 48 + 72), available)
}

/// Play buttons of the title screen from `y0`, 24 apart; returns them and the y of the last one.
/// `demo`: demo launch, with whether the demo world exists; `refusal`: why multiplayer is refused.
fn title_play_buttons(
    m: &dyn rc_text::Metrics,
    t: &dyn Fn(&str) -> String,
    (x, y0): (i32, i32),
    demo: Option<bool>,
    refusal: Option<&str>,
) -> (Vec<Widget>, i32) {
    if let Some(present) = demo {
        // "Play Demo" opens or creates the demo world; "Reset Demo" needs one to delete.
        let mut reset = Widget::button(RESET_DEMO, x, y0 + 24, 200, &t("menu.resetdemo"));
        reset.active = present;
        return (vec![Widget::button(PLAY_DEMO, x, y0, 200, &t("menu.playdemo")), reset], y0 + 24);
    }
    // Rustcraft: singleplayer through the integrated server, no Realms.
    let mut multiplayer = Widget::button(MULTIPLAYER, x, y0 + 24, 200, &t("menu.multiplayer"));
    let mut realms = Widget::button(REALMS, x, y0 + 48, 200, &t("menu.online")).inactive();
    // Multiplayer refused by the launcher or the account (ban, username to change): buttons
    // greyed out with the reason in a tooltip, like the game (`rc_client::session`).
    if let Some(k) = refusal {
        multiplayer.set_tooltip(m, &t(k));
        multiplayer.active = false;
        realms.set_tooltip(m, &t(k));
    }
    (vec![Widget::button(SINGLEPLAYER, x, y0, 200, &t("menu.singleplayer")), multiplayer, realms], y0 + 48)
}

fn title_widgets(gui: &Gui, (w, h): (i32, i32), demo: Option<bool>, refusal: Option<&str>) -> Vec<Widget> {
    let t = |k: &str| tr(&gui.lang, k, &[]);
    let x = w / 2 - 100;
    let (mut v, last) = title_play_buttons(gui, &t, (x, h / 4 + 48), demo, refusal);
    // Icon row 24 under the last play button, options and quit 24 lower.
    let icons_y = last + 24;
    let icon = |i: i32| w / 2 - (3 * 20 + 2 * 4) / 2 + (i - 1) * 24;
    let mut friends = title_friends(gui, &t, (w, h), crate::menus::friends_available());
    friends.y = icons_y;
    v.push(friends);
    // Tooltips specific to the common language and accessibility buttons.
    v.push(
        Widget::new(LANGUAGE, Kind::Icon("icon/language"), icon(2), icons_y, 20, 20, chars(&t("options.language")))
            .with_tooltip(gui, &t("options.language.tooltip")),
    );
    v.push(
        Widget::new(
            ACCESSIBILITY,
            Kind::Icon("icon/accessibility"),
            icon(3),
            icons_y,
            20,
            20,
            chars(&t("options.accessibility")),
        )
        .with_tooltip(gui, &t("options.accessibility.tooltip")),
    );
    v.push(Widget::button(OPTIONS, x, icons_y + 24, 98, &t("menu.options")));
    v.push(Widget::button(QUIT, w / 2 + 2, icons_y + 24, 98, &t("menu.quit")));
    // Copyright notice (bottom right), a button without its frame: "Credits & Attribution".
    let credits = t("title.credits");
    let width = rc_text::width(gui, &chars(&credits));
    let (cx, cy) = credits_corner(gui, width);
    let area = Kind::Area { sound: true, outline: false, extra: 0 };
    v.push(Widget::new(CREDITS, area, cx, cy, width, 10, Vec::new()).saying(|s| {
        s.title = Some(tr(&gui.lang, "gui.narrate.button", &[credits]));
        s.usage = Some([t("narration.button.usage.focused"), t("narration.button.usage.hovered")]);
    }));
    v
}

/// Logo of the title and accessibility onboarding screens (§ 1.2): 256 × 44 at y 30 on an image
/// treated as 256 × 64, then the "RUST EDITION" subtitle generated by Rustcraft (`rc_assets::gui`)
/// in place of the game's "Java Edition" (user's choice). The game draws its subtitle 128 × 14 at
/// y 67 (7 into the logo); ours is drawn whole, 128 × 16 at y 66: its outline and relief fill the
/// image's last rows, which the game's crop would cut.
pub(crate) fn draw_logo(gui: &mut Gui, minceraft: bool, color: u32) {
    let w = gui.width as i32;
    let logo = if minceraft { "tex/gui/title/minceraft" } else { "tex/gui/title/minecraft" };
    gui.sprite_region_color(logo, (256.0, 64.0), (0.0, 0.0), [(w / 2 - 128) as f32, 30.0, 256.0, 44.0], color);
    gui.sprite_region_color("rustcraft/edition", (128.0, 16.0), (0.0, 0.0), [(w / 2 - 64) as f32, 66.0, 128.0, 16.0], color);
}

fn draw_title(t: &mut Title, gui: &mut Gui, q: &wgpu::Queue, mouse: Option<(f32, f32)>, time: f64) {
    let (logo_alpha, alpha) = t.alphas();
    let la = ((logo_alpha * 255.0) as u32) << 24;
    let a = ((alpha * 255.0) as u32) << 24;
    if la == 0 && a == 0 {
        return;
    }
    let (w, h) = (gui.width as i32, gui.height as i32);
    gui.next_layer();
    draw_logo(gui, t.minceraft, la | 0xff_ffff);
    if a == 0 {
        return;
    }
    // Fields borrowed apart (not `Title::texts`): the splash and the panel are used beside them.
    let splash = t.splash.as_deref();
    let texts = t.texts.get(gui, t.keep_texts, |gui| TitleTexts::new(gui, splash));
    // Splash (§ 1.3): yellow, rotated by −20°, pulsing over 1 s.
    if let Some(s) = splash {
        let tw = texts.splash_width;
        let ms = (time * 1000.0) as u64 % 1000;
        let phase = 1.8 - ((ms as f32 / 1000.0 * std::f32::consts::TAU).sin()).abs() * 0.1;
        let k = phase * 100.0 / (tw + 32.0);
        let mark = gui.mark();
        gui.text(q, s, -tw / 2.0, -8.0, a | 0xff_ff00, true, 0);
        let (sin, cos) = (-20f32).to_radians().sin_cos();
        gui.transform_since(mark, [cos * k, sin * k, -sin * k, cos * k, (w / 2 + 123) as f32, 69.0]);
    }
    // Version (§ 1.5) at the bottom left, copyright at the bottom right.
    gui.text(q, &texts.version, 2.0, (h - 10) as f32, a | 0xff_ffff, true, 0);
    let focus = t.panel.focus.and_then(|i| t.panel.widgets.get(i)).is_some_and(|w| w.id == CREDITS);
    let hover = focus || mouse.is_some_and(|m| over_credits(gui, texts.credits_width, m));
    let (cx, cy) = credits_corner(gui, texts.credits_width);
    gui.text(q, texts.credits(hover), cx as f32, cy as f32, a | 0xff_ffff, true, 0);
    for wd in &mut t.panel.widgets {
        wd.alpha = alpha;
    }
    t.panel.draw(gui, q, mouse, time);
}

#[cfg(test)]
mod joining_tests;
#[cfg(test)]
mod waiting_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Out-of-world screens whose labels are kept between frames: title screen, connection,
    /// loading, online play warning, reconfiguration; each its own stack, top drawn.
    fn screens_with_kept_texts(o: &Options, keep: bool) -> Vec<Front> {
        let open = |setup: &dyn Fn(&mut Front)| {
            let mut front = Front::new(Vec::new(), "Player".into());
            // Same draws on both paths (the rare "Minceraft" logo, one title in 10,000).
            front.rng = JavaRandom::new(1);
            setup(&mut front);
            for screen in &mut front.stack {
                if let Screen::Title(t) = screen {
                    t.keep_texts = keep;
                }
            }
            front
        };
        vec![
            open(&|f| f.open_title(o, false)),
            open(&|f| {
                f.open_title(o, false);
                f.open_connecting();
            }),
            open(&|f| f.respawn_loading(LoadReason::Other)),
            open(&|f| {
                f.open_title(o, false);
                f.open_notice(crate::notices::NoticeKind::Multiplayer);
            }),
            open(&|f| f.open_reconfig()),
        ]
    }

    /// Text of the title screen's button `id`.
    fn title_button(front: &Front, id: u32) -> String {
        let Some(Screen::Title(t)) = front.stack.last() else { panic!("title screen on top") };
        t.panel.get(id).expect("button").msg.iter().map(|s| s.c).collect()
    }

    /// `RUSTCRAFT_OPT_TRANSLATED_LABEL_MEMO` and `RUSTCRAFT_OPT_TITLE_TEXT_CACHE`: 100 frames of the
    /// screens of [`screens_with_kept_texts`], labels and title texts built on every frame (old
    /// path) against kept ones, place the same vertices on every frame, through a resize and the
    /// game's languages en_us → fr_fr → ar_sa, the mouse over the copyright notice at times; the
    /// language changes show, and the title screen's buttons follow them (they stayed in the
    /// previous language when the language menu closed over the title screen).
    #[test]
    fn kept_labels_draw_the_frames_of_labels_built_every_frame() {
        use crate::gui::{GuiOpts, tests_opt};
        let Some(e) = tests_opt::env() else { return };
        let Some(tables) = tests_opt::game_languages(&["en_us", "fr_fr", "ar_sa"]) else { return };
        let tables: Vec<_> = tables.into_iter().map(std::sync::Arc::new).collect();
        let o = Options::default();
        let mut paths = [false, true].map(|keep| {
            let gui = tests_opt::gui(&e, GuiOpts { label_memo: keep, ..tests_opt::ALL });
            (gui, screens_with_kept_texts(&o, keep))
        });
        let mut frames = Vec::new();
        for frame in 0..100 {
            let language = match frame {
                0..40 => 0,
                40..70 => 1,
                _ => 2,
            };
            let mut placed = Vec::new();
            for (gui, screens) in &mut paths {
                if !std::sync::Arc::ptr_eq(&gui.lang, &tables[language]) {
                    gui.lang = tables[language].clone();
                }
                gui.scale_option = 3;
                if frame < 25 { gui.begin(tests_opt::W, tests_opt::H) } else { gui.begin(1366, 768) }
                let over_credits = (10..20).contains(&frame) || (80..90).contains(&frame);
                let mouse = if over_credits { (gui.width - 5.0, gui.height - 5.0) } else { (gui.width / 2.0, 100.0) };
                for front in screens.iter_mut() {
                    front.draw(gui, &e.queue, &o, Some(mouse), 0.0);
                }
                placed.push(tests_opt::layer_bytes(gui));
            }
            let first = placed[0].iter().zip(&placed[1]).position(|(a, b)| a != b);
            assert!(placed[0].len() == placed[1].len() && first.is_none(), "frame {frame}: layers differ (byte {first:?})");
            frames.push(placed.swap_remove(0));
        }
        assert!(frames[39] != frames[40] && frames[69] != frames[70], "the language changes show");
        assert!(frames[9] != frames[10], "the copyright notice is underlined under the mouse");
        for (_, screens) in &paths {
            let want = widgets::tr(&tables[2], "menu.singleplayer", &[]);
            assert_eq!(title_button(&screens[0], SINGLEPLAYER), want, "title buttons in the language shown");
        }
    }

    /// Micro-bench of one frame of the title screen at 1600 × 900, scale 3 (loaded machine
    /// possible): old paths against each switch of the interface's texts alone, then all of them;
    /// µs per frame (best of 5 × 2,000 frames) and bytes allocated per frame. Main thread by
    /// nature. `RUSTCRAFT_OPT_TRANSLATE_PLAIN=0 RUSTCRAFT_OPT_STYLED_CHARS_RESERVE=0` for the old
    /// translation and styling (read once per process).
    /// `cargo test --release -p rc-app title_frame_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn title_frame_bench() {
        use crate::gui::{GuiOpts, tests_opt};
        let Some(e) = tests_opt::env() else { return };
        let o = Options::default();
        let old = GuiOpts { label_memo: false, monomorphic_width: false, style_ptr_eq: false, ..tests_opt::ALL };
        for (name, opts, keep_texts) in [
            ("old", old, false),
            ("title text cache", old, true),
            ("one-loop width", GuiOpts { monomorphic_width: true, ..old }, false),
            ("style by address", GuiOpts { style_ptr_eq: true, ..old }, false),
            ("all", tests_opt::ALL, true),
        ] {
            let mut gui = tests_opt::gui(&e, opts);
            let mut front = screens_with_kept_texts(&o, keep_texts).swap_remove(0);
            let mut frame = |gui: &mut Gui| {
                gui.scale_option = 3;
                gui.begin(tests_opt::W, tests_opt::H);
                front.draw(gui, &e.queue, &o, Some((10.0, 10.0)), 0.0);
            };
            (0..200).for_each(|_| frame(&mut gui));
            let best = (0..5)
                .map(|_| {
                    let t = Instant::now();
                    (0..2_000).for_each(|_| frame(&mut gui));
                    t.elapsed().as_secs_f64() * 1e6 / 2_000.0
                })
                .fold(f64::MAX, f64::min);
            let bytes = crate::debug_sys::allocated_bytes(|| (0..100).for_each(|_| frame(&mut gui))) / 100;
            eprintln!("title frame, {name:<18} {best:>7.2} µs  {bytes:>6} B allocated");
        }
    }

    /// Title friends button, first icon of the row: greyed without a tooltip while the friends list is
    /// unavailable (always for now), active with the game's tooltip otherwise, like the pause one.
    #[test]
    fn title_friends_button_follows_availability() {
        struct Fixed;
        impl rc_text::Metrics for Fixed {
            fn advance(&self, _font: &str, _c: char) -> (f32, f32) {
                (6.0, 1.0)
            }
        }
        let t = |k: &str| k.to_owned();
        let on = title_friends(&Fixed, &t, (320, 240), true);
        assert_eq!((on.id, on.x, on.y, on.w, on.active), (FRIENDS, 126, 180, 20, true));
        let tip: String = on.tooltip.iter().flatten().map(|s| s.c).collect();
        assert_eq!(tip, "gui.friends.open.tooltip");
        let off = title_friends(&Fixed, &t, (320, 240), false);
        assert!(!off.active && off.tooltip.is_empty());
    }

    /// Account notices of the first title screen: after the accessibility welcome, in the game's
    /// order, each a link confirmation ("Acknowledge" closes it); never on a later title screen.
    #[test]
    fn account_notices_follow_the_welcome_in_order() {
        let lang = rc_text::Lang::default();
        let mut f = Front::new(Vec::new(), "x".into());
        let mut o = Options::default();
        o.set("onboardAccessibility", crate::options::Val::B(true));
        f.open_title(&o, true);
        assert!(f.account_notices_pending);
        assert!(!f.title_waits_for_account(), "the welcome on top takes the input");
        let texts = ["ban", "name", "skin"].map(|t| (Component::text(t), Component::text("")));
        f.stack_account_notices(&lang, texts.to_vec());
        // Readings in (as `insert_account_notices` leaves it): only the notices still hold a quick play.
        f.account_notices_pending = false;
        let order: Vec<&str> = f
            .stack
            .iter()
            .rev()
            .map(|s| match s {
                Screen::Onboarding(_) => "welcome",
                Screen::Link(c, url) if url == crate::notices::SUSPENSION_HELP => match &c.title.content {
                    rc_text::Content::Text(t) => t.as_str(),
                    _ => "?",
                },
                Screen::Title(_) => "title",
                _ => "other",
            })
            .collect();
        assert_eq!(order, ["welcome", "ban", "name", "skin", "title"]);
        f.stack.pop();
        assert!(!f.startup_screens_done(), "a quick play waits for the notices");
        f.stack.truncate(2);
        assert!(!f.startup_screens_done(), "the last notice still holds it");
        f.stack.truncate(1);
        assert!(f.startup_screens_done());
        f.open_title(&o, false);
        assert!(!f.account_notices_pending, "only the first title screen");
        assert!(f.startup_screens_done());
    }

    /// Account readings still pending on the first title screen: the title takes no input (nothing
    /// can open over it before the notices); notices arriving after its fade make it fade in again
    /// once they close, like the game's title screen opened after them.
    #[test]
    fn first_title_waits_for_the_account_readings() {
        let lang = rc_text::Lang::default();
        let mut o = Options::default();
        o.set("onboardAccessibility", crate::options::Val::B(false));
        let mut f = Front::new(Vec::new(), "x".into());
        f.open_title(&o, true);
        assert!(f.title_waits_for_account());
        let Some(Screen::Title(t)) = f.stack.first_mut() else { panic!("title screen") };
        (t.fading, t.fade_start) = (false, Some(Instant::now()));
        f.stack_account_notices(&lang, vec![(Component::text("ban"), Component::text(""))]);
        let Some(Screen::Title(t)) = f.stack.first() else { panic!("title screen") };
        assert!(t.fading && t.fade_start.is_none(), "fade again after the notices");
        f.account_notices_pending = false;
        f.stack.truncate(1);
        assert!(!f.title_waits_for_account());
        // Through the input path (GPU): a click on the copyright notice opens nothing while waiting.
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        gui.begin(tests_opt::W, tests_opt::H);
        let corner = (gui.width - 5.0, gui.height - 5.0);
        f.open_title(&o, true);
        assert!(f.press(&gui, &mut o, corner, 0, false).is_empty(), "no input while waiting");
        f.account_notices_pending = false;
        let opened = f.press(&gui, &mut o, corner, 0, false);
        assert!(matches!(opened.as_slice(), [Action::Menu(_)]), "credits once the readings are in");
    }

    /// Demo launch: "Play Demo" and "Reset Demo" in place of the play buttons (reset inactive
    /// without a demo world), so the rows below come one step higher; " Demo" after the version.
    #[test]
    fn demo_title_buttons_replace_the_play_buttons() {
        struct Fixed;
        impl rc_text::Metrics for Fixed {
            fn advance(&self, _font: &str, _c: char) -> (f32, f32) {
                (6.0, 1.0)
            }
        }
        let t = |k: &str| k.to_owned();
        let ids = |v: &[Widget]| v.iter().map(|w| (w.id, w.y, w.active)).collect::<Vec<_>>();
        let (absent, last) = title_play_buttons(&Fixed, &t, (60, 108), Some(false), None);
        assert_eq!(ids(&absent), [(PLAY_DEMO, 108, true), (RESET_DEMO, 132, false)]);
        assert_eq!(last, 132);
        let (present, _) = title_play_buttons(&Fixed, &t, (60, 108), Some(true), None);
        assert!(present[1].active);
        let (normal, last) = title_play_buttons(&Fixed, &t, (60, 108), None, None);
        assert_eq!(normal.iter().map(|w| w.id).collect::<Vec<_>>(), [SINGLEPLAYER, MULTIPLAYER, REALMS]);
        assert_eq!(last, 156);
        assert_eq!(version_line(true), format!("Minecraft {VERSION_NAME} Demo"));
        assert_eq!(version_line(false), format!("Minecraft {VERSION_NAME}"));
    }

    /// Just-created world: the loading screen stays 500 ms after the world is ready
    /// (the old code closed it at once), and stays even if the condition drops. Instants given
    /// by the test: the verdict never depends on the time between two lines.
    #[test]
    fn new_world_keeps_loading_screen_half_a_second() {
        let ms = std::time::Duration::from_millis;
        let t0 = Instant::now();
        let mut f = Front::new(Vec::new(), "x".into());
        f.close_delay = ms(500);
        f.enter_world();
        f.chunks_started();
        assert!(!f.loading_done_at(true, t0));
        assert!(f.is_open());
        assert!(!f.loading_done_at(false, t0 + ms(499)), "closed before the 500 ms");
        assert!(f.is_open());
        assert!(f.loading_done_at(false, t0 + ms(500)));
        // Respawn (portal) afterwards: new loading without delay.
        f.respawn_loading(LoadReason::Other);
        f.chunks_started();
        assert!(f.loading_done(true));
        // Without delay: closed as soon as ready.
        f.close_delay = std::time::Duration::ZERO;
        f.enter_world();
        f.chunks_started();
        assert!(f.loading_done(true));
    }

    /// Disconnect title by phase: failed while connecting or logging in ("after transfer" for a
    /// transferred connection), lost from the configuration on (a refused server pack, a proxy
    /// kick), as in play.
    #[test]
    fn disconnect_title_follows_the_connection_phase() {
        let mut f = Front::new(Vec::new(), "x".into());
        assert_eq!(f.disconnect_title(), "connect.failed");
        f.transfer_connection = true;
        assert_eq!(f.disconnect_title(), "connect.failed.transfer");
        f.login_finished = true;
        assert_eq!(f.disconnect_title(), "disconnect.lost", "configuration phase");
        f.transfer_connection = false;
        assert_eq!(f.disconnect_title(), "disconnect.lost");
        f.login_finished = false;
        f.in_world = true;
        assert_eq!(f.disconnect_title(), "disconnect.lost");
        // A singleplayer world starts a fresh connection.
        f.in_world = false;
        f.login_finished = true;
        f.transfer_connection = true;
        f.open_solo_loading(std::sync::Arc::default());
        assert_eq!(f.disconnect_title(), "connect.failed");
        // Quick play: its own title until the network connection is open (unknown host, refused
        // connection), then a failed connection; a transfer still names itself first.
        f.quick_play_connection = true;
        assert_eq!(f.disconnect_title(), "quickplay.error.title");
        f.transfer_connection = true;
        assert_eq!(f.disconnect_title(), "connect.failed.transfer");
        f.transfer_connection = false;
        f.connection_opened();
        assert_eq!(f.disconnect_title(), "connect.failed", "refused during the login");
        f.quick_play_connection = true;
        f.open_solo_loading(std::sync::Arc::default());
        assert_eq!(f.disconnect_title(), "connect.failed");
    }

    /// Transfer during the configuration: the closed connection's screen gives way with what was
    /// over it (code of conduct), its parent is on top again and the new attempt opens its own
    /// (the old one stayed on top and the new connection never started).
    #[test]
    fn transfer_replaces_the_connection_screen() {
        let mut f = Front::new(Vec::new(), "x".into());
        // The reconfiguration screen stands for the parent (server list).
        f.stack.push(Screen::Reconfig(Box::default()));
        f.open_connecting();
        f.open_notice(crate::notices::NoticeKind::Multiplayer);
        f.close_connecting();
        assert!(matches!(f.stack.as_slice(), [Screen::Reconfig(_)]) && !f.is_connecting());
        f.open_connecting();
        assert!(f.is_connecting() && f.stack.len() == 2);
        // Without a connection screen (transfer in play): nothing removed.
        f.stack.pop();
        f.close_connecting();
        assert!(matches!(f.stack.as_slice(), [Screen::Reconfig(_)]));
    }

    /// Disconnection from a connection screen: back to its parent; with multiplayer refused, a new
    /// title screen, where its `gui.toTitle` button says it goes (it led to the server list).
    #[test]
    fn refused_multiplayer_disconnects_to_the_title_screen() {
        let o = Options::default();
        let mut f = Front::new(Vec::new(), "x".into());
        for to_title in [false, true] {
            f.stack.clear();
            f.stack.push(Screen::Reconfig(Box::default()));
            f.open_connecting();
            f.disconnect_parent(&o, false, to_title);
            if to_title {
                assert!(matches!(f.stack.as_slice(), [Screen::Title(_)]));
            } else {
                assert!(matches!(f.stack.as_slice(), [Screen::Reconfig(_)]));
            }
        }
        // Integrated server: the title screen in both cases.
        for to_title in [false, true] {
            f.stack.clear();
            f.disconnect_parent(&o, true, to_title);
            assert!(matches!(f.stack.as_slice(), [Screen::Title(_)]));
        }
    }

    /// Names of the portal background images: those built on every frame before.
    #[test]
    fn portal_frame_names() {
        let names = portal_frames();
        assert_eq!(names[0], "tex/block/nether_portal");
        assert_eq!(names[1], "tex/block/nether_portal#1");
        assert_eq!(names[31], "tex/block/nether_portal#31");
        assert!(std::ptr::eq(names, portal_frames()), "built once");
    }

    /// Singleplayer: loading screen opened right away (the old code went through the
    /// connection screen), with map and bar; it does not close before `login`, which it crosses
    /// keeping the preparation; a respawn goes back to text only.
    #[test]
    fn solo_opens_the_loading_screen_with_its_map() {
        let mut f = Front::new(Vec::new(), "x".into());
        f.open_solo_loading(std::sync::Arc::default());
        assert!(!f.is_connecting());
        assert!(matches!(f.stack.last(), Some(Screen::Loading(l)) if l.prep.is_some() && !l.joined));
        f.chunks_started();
        assert!(!f.loading_done(true), "closed before login");
        f.enter_world();
        assert_eq!(f.stack.len(), 1);
        assert!(matches!(f.stack.last(), Some(Screen::Loading(l)) if l.prep.is_some() && l.joined));
        f.chunks_started();
        assert!(f.loading_done(true));
        f.respawn_loading(LoadReason::Other);
        assert!(matches!(f.stack.last(), Some(Screen::Loading(l)) if l.prep.is_none()));
        // Multiplayer: text only.
        f.enter_world();
        assert!(matches!(f.stack.last(), Some(Screen::Loading(l)) if l.prep.is_none()));
    }

    /// Game layout: text above the map (centre - 17 × 2 - 27), otherwise centre - 50;
    /// opaque colours, black without status.
    #[test]
    fn loading_layout_and_colors() {
        assert_eq!(loading_text_top(480, true), 179);
        assert_eq!(loading_text_top(480, false), 190);
        use rc_sim::prep::Status;
        assert_eq!(status_color(None), 0xff00_0000);
        assert_eq!(status_color(Some(Status::Full)), 0xffff_ffff);
        assert_eq!(status_color(Some(Status::Empty)), 0xff54_5454);
        assert_eq!(status_color(Some(Status::Light)), 0xffff_e0a0);
    }

    /// Accessibility onboarding of the first launch: logo opaque during the fade, the rest at 0;
    /// without onboarding, logo faded like the rest (the old code always faded the logo).
    #[test]
    fn logo_kept_through_fade_after_onboarding() {
        let t0 = Instant::now();
        let mut o = Options::default();
        let mut f = Front::new(Vec::new(), "x".into());
        o.set("onboardAccessibility", crate::options::Val::B(true));
        f.open_title(&o, true);
        let Some(Screen::Title(t)) = f.stack.first_mut() else { panic!("title screen") };
        assert_eq!(t.alphas_at(t0), (1.0, 0.0));
        o.set("onboardAccessibility", crate::options::Val::B(false));
        f.open_title(&o, true);
        let Some(Screen::Title(t)) = f.stack.first_mut() else { panic!("title screen") };
        assert_eq!(t.alphas_at(t0), (0.0, 0.0));
        assert_eq!(t.alphas_at(t0 + std::time::Duration::from_secs(3)), (1.0, 1.0));
    }

    #[test]
    fn splash_dates_and_filter() {
        let lines =
            splash_lines("  A  \n\nThis message will never appear on the splash screen, isn't that weird?\nB\n");
        assert_eq!(lines, ["A", "B"]);
        let mut rng = JavaRandom::new(1);
        assert_eq!(pick_splash(&lines, (24, 12), "x", &mut rng).as_deref(), Some("Merry X-mas!"));
        assert_eq!(pick_splash(&lines, (31, 10), "x", &mut rng).as_deref(), Some("OOoooOOOoooo! Spooky!"));
        assert!(pick_splash(&[], (2, 2), "x", &mut rng).is_none());
        let s = pick_splash(&lines, (2, 2), "x", &mut rng).unwrap();
        assert!(s == "A" || s == "B");
    }

    #[test]
    fn civil_date_is_plausible() {
        let (d, m) = day_month();
        assert!((1..=31).contains(&d) && (1..=12).contains(&m));
    }
}
