//! Pack screen: available and selected packs of a folder, order, search, confirmation of
//! incompatible packs, watched folder, file drop. Two uses of the same screen, like in the game:
//! "Resource Packs" of the options (`docs/specs/resource-packs.md` § 4, `option-menus.md` § 3.13),
//! whose "Done" rewrites `options.txt` and reloads the resources if the list changed, and the data
//! packs of a new world (`create_world.rs`, `world-screens.md` § 2).

use hashbrown::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use rc_assets::packs::Compat;
use rc_text::{Component, StyledChar};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState};

use crate::App;
use crate::gui::Gui;
use crate::options::{Options, Val};
use crate::pack_shaders::warning;
use crate::pack_stack::{self, FolderWatch, PackEntry};
use crate::server_list::Column;
use crate::widgets::{self, Event, Kind, Panel, TextField, Widget, chars, tr};
use crate::world_list::{In as Input, feed};

mod narration;

const SEARCH: u32 = 1;
const OPEN_FOLDER: u32 = 2;
const DONE: u32 = 3;
const AVAILABLE: u32 = 4;
const SELECTED: u32 = 5;
const YES: u32 = 10;
const NO: u32 = 11;

const HEADER: i32 = 49;
const FOOTER: i32 = 33;
const LIST_W: i32 = 200;
const ENTRY_H: i32 = 36;
const TITLE_H: i32 = 13;
const DESC_W: f32 = 157.0;

/// List: 0 available, 1 selected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Available,
    Selected,
}

/// Row of a list: its title is the first entry, reached by the keyboard and the mouse like a pack.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Row {
    Title,
    Pack(String),
}

/// Key acting on the chosen pack.
#[derive(PartialEq, Eq, Debug)]
enum PackKey {
    /// Select or remove.
    Toggle(String),
    /// Up (−1) or down (+1) in the selected ones.
    Move(String, i32),
}

/// Confirmation in progress: selection of an incompatible pack, or copy of dropped files.
enum Confirm {
    Incompatible(String, Column),
    Drop(Vec<PathBuf>, Column),
    /// Warning (symbolic link refused) or alert (files that are not packs):
    /// "Back" closes it.
    Notice(Column),
}

/// Displayed pack: known entry, or the server's active pack (fixed, at the head of the selected ones).
#[derive(Clone)]
struct Shown {
    entry: PackEntry,
    /// Server pack: neither removed nor moved.
    fixed: bool,
    /// Decorated description (source), in gray.
    desc: Component,
}

pub(crate) struct PackScreen {
    /// Available (display order) and selected (top = highest priority).
    available: Vec<String>,
    selected: Vec<String>,
    /// Player's choice on opening (bottom to top), to know whether a reload is needed.
    initial: Vec<String>,
    known: HashMap<String, Shown>,
    /// Key of the title.
    title: &'static str,
    pub panel: Panel,
    size: (i32, i32),
    /// Mouse when the packs were last drawn (narrator).
    mouse: Option<(f32, f32)>,
    scroll: [f32; 2],
    /// Scroll bar held by the mouse: its list, last ordinate of the mouse.
    held_bar: Option<(Side, f32)>,
    /// Row chosen in each list by keyboard or click. The focus is the panel's (`list_focus`): a list
    /// without it remembers its row.
    rows: [Option<Row>; 2],
    /// Icons: slot `dyn/pack_icon/<i>` per pack (`None`: unknown icon); to write.
    icons: HashMap<String, Option<usize>>,
    uploads: Vec<(usize, Vec<u8>)>,
    /// What to say of the shaders of a pack; `None`: data packs.
    shader_case: Option<fn(&Path) -> Option<warning::Case>>,
    /// Its answers, asked on another thread the first time the mouse is over the name of a pack.
    shader_cases: HashMap<String, Arc<OnceLock<Option<warning::Case>>>>,
    /// The fixed pack is the one of the world, not one of a server.
    world_pack: bool,
    confirm: Option<Confirm>,
    watch: FolderWatch,
    inworld: bool,
    search_text: String,
    /// The last input was an accepted dropped file: the files of one drop arrive one event each.
    dropping: bool,
    /// A dropped pack could not be copied (`copy_failure`).
    copy_failed: bool,
}

/// Notification of packs that could not be copied, `place` naming where they were to go.
pub(crate) fn copy_failure(place: String) -> (Component, Component) {
    (Component::translate("pack.copyFailure", vec![]), Component::text(place))
}

/// Texts of an entry of width `max`: name cut with "...", description on two lines.
fn entry_text(
    m: &dyn rc_text::Metrics,
    name: &[StyledChar],
    desc: &[StyledChar],
    max: f32,
) -> (Vec<StyledChar>, Vec<Vec<StyledChar>>) {
    (rc_text::clamp(m, name, max as i32), desc_lines(m, desc, max))
}

/// Description on two lines at most, like the game: if some remains, the second loses the width
/// of "..." at its end (measured on itself, not on the allowed width) and ends with "...".
pub(crate) fn desc_lines(m: &dyn rc_text::Metrics, desc: &[StyledChar], max: f32) -> Vec<Vec<StyledChar>> {
    let mut lines = rc_text::wrap(m, desc, max);
    if lines.len() > 2 {
        lines.truncate(2);
        let dots = chars("...");
        let last = &mut lines[1];
        let n = rc_text::fit(m, last, rc_text::width(m, last) - rc_text::width(m, &dots));
        last.truncate(n);
        last.extend(dots);
    }
    lines
}

fn styled(c: &Component, lang: &rc_text::Lang) -> Vec<StyledChar> {
    rc_text::styled_chars(&rc_text::flatten(c, lang))
}

fn plain(c: &Component, lang: &rc_text::Lang) -> String {
    rc_text::plain_string(c, lang)
}

fn gray(mut c: Component) -> Component {
    if c.style.color.is_none() {
        c.style.color = Some(0x808080);
    }
    c
}

/// 64 × 64 image (nearest neighbor) of a `pack.png`.
fn icon_rgba(png: &[u8]) -> Option<Vec<u8>> {
    let img = rc_assets::texture::Image::decode_png(png)?;
    if img.width == 0 || img.height == 0 {
        return None;
    }
    let mut out = vec![0u8; 64 * 64 * 4];
    for y in 0..64u32 {
        for x in 0..64u32 {
            let sx = (x * img.width / 64) as usize;
            let sy = (y * img.height / 64) as usize;
            let s = (sy * img.width as usize + sx) * 4;
            let d = ((y * 64 + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&img.rgba[s..s + 4]);
        }
    }
    Some(out)
}

/// Left edge of a list on a screen of width `w`.
fn list_left(w: i32, side: Side) -> i32 {
    match side {
        Side::Available => w / 2 - 15 - LIST_W,
        Side::Selected => w / 2 + 15,
    }
}

/// Components in the Tab order. The two lists are drawn by the screen: here they only hold the focus
/// and the place the arrows leave from and reach.
fn components((w, h): (i32, i32), search: TextField, open: &str, done: &str) -> Vec<Widget> {
    let list = |id: u32, side: Side| {
        let mut l = Widget::new(id, Kind::Title, list_left(w, side), HEADER, LIST_W, h - HEADER - FOOTER, Vec::new());
        l.drawn = false;
        l
    };
    let x0 = (w - 308) / 2;
    vec![
        Widget::new(SEARCH, Kind::Field(Box::new(search)), w / 2 - 100, 30, 200, 15, Vec::new()),
        list(AVAILABLE, Side::Available),
        list(SELECTED, Side::Selected),
        Widget::button(OPEN_FOLDER, x0, h - 26, 150, open),
        Widget::button(DONE, x0 + 158, h - 26, 150, done),
    ]
}

/// List that has the focus.
fn list_focus(panel: &Panel) -> Option<Side> {
    match panel.widgets.get(panel.focus?)?.id {
        AVAILABLE => Some(Side::Available),
        SELECTED => Some(Side::Selected),
        _ => None,
    }
}

/// Place of a chosen row (0: title) in a list showing `packs`.
fn row_index(row: Option<&Row>, packs: &[String]) -> Option<usize> {
    match row? {
        Row::Title => Some(0),
        Row::Pack(id) => packs.iter().position(|p| p == id).map(|i| i + 1),
    }
}

/// Key pressed (Escape apart), `packs` being the packs shown by each list. A focused list comes
/// first: validation and Shift + arrow act on its chosen pack, the vertical arrows walk its rows,
/// title included. Past its ends, and with a horizontal arrow, the choice is dropped and the focus
/// goes to the next component; Tab leaves at once and the row is found again on return. A list
/// without a chosen row is entered by its title, or by its last row when going up or back.
fn keyboard(
    panel: &mut Panel,
    rows: &mut [Option<Row>; 2],
    packs: &[Vec<String>; 2],
    k: KeyCode,
    mods: ModifiersState,
    ev: &mut Vec<Event>,
) -> Option<PackKey> {
    panel.note_key(k);
    let row = |list: usize, n: usize| if n == 0 { Row::Title } else { Row::Pack(packs[list][n - 1].clone()) };
    let backwards = k == KeyCode::ArrowUp || k == KeyCode::Tab && mods.shift_key();
    let entrance = |list: usize| Some(row(list, if backwards { packs[list].len() } else { 0 }));
    if let Some(side) = list_focus(panel) {
        let i = side as usize;
        let at = row_index(rows[i].as_ref(), &packs[i]);
        let pack = at.filter(|&n| n > 0).map(|n| packs[i][n - 1].clone());
        match k {
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => return pack.map(PackKey::Toggle),
            KeyCode::ArrowUp | KeyCode::ArrowDown if mods.shift_key() && pack.is_some() => {
                return pack.map(|id| PackKey::Move(id, if backwards { -1 } else { 1 }));
            }
            KeyCode::Tab | KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let Some(n) = at else {
                    rows[i] = entrance(i);
                    return None;
                };
                let next = match k {
                    KeyCode::ArrowUp => n.checked_sub(1),
                    KeyCode::ArrowDown => (n < packs[i].len()).then_some(n + 1),
                    _ => None,
                };
                if let Some(n) = next {
                    rows[i] = Some(row(i, n));
                    return None;
                }
                if k != KeyCode::Tab {
                    rows[i] = None;
                }
            }
            _ => {}
        }
    }
    let before = panel.focus;
    panel.key(k, mods, ev);
    if panel.focus != before
        && let Some(side) = list_focus(panel)
        && rows[side as usize].is_none()
    {
        rows[side as usize] = entrance(side as usize);
    }
    None
}

impl PackScreen {
    /// A question is asked over the packs, that only an answer closes.
    pub(crate) fn asks(&self) -> bool {
        matches!(self.confirm, Some(Confirm::Incompatible(..) | Confirm::Drop(..)))
    }

    /// Screen on the folder of `watch`, showing the packs as `stack` last read them; the caller
    /// then reads the folder again (`reread`), like the game: a selected pack keeps the card of the
    /// reading before.
    pub(crate) fn new(
        stack: &pack_stack::PackStack,
        watch: FolderWatch,
        title: &'static str,
        inworld: bool,
    ) -> PackScreen {
        let mut s = PackScreen {
            available: Vec::new(),
            selected: Vec::new(),
            initial: stack.selected.clone(),
            known: HashMap::new(),
            title,
            panel: Panel::default(),
            size: (-1, -1),
            mouse: None,
            scroll: [0.0; 2],
            held_bar: None,
            rows: [None, None],
            icons: HashMap::new(),
            uploads: Vec::new(),
            shader_case: None,
            shader_cases: HashMap::new(),
            world_pack: false,
            confirm: None,
            watch,
            inworld,
            search_text: String::new(),
            dropping: false,
            copy_failed: false,
        };
        s.fill(stack, stack.selected.iter().rev().cloned().collect());
        s
    }

    /// The packs were read again into `stack`.
    pub(crate) fn reread(&mut self, stack: &pack_stack::PackStack) {
        self.fill(stack, self.selected.clone());
        self.icons.clear();
        self.shader_cases.clear();
    }

    /// The folder is to be read again (called every frame).
    pub(crate) fn due(&mut self, now: Instant) -> bool {
        self.watch.due(now)
    }

    /// The player's choice, from the lowest priority to the highest.
    pub(crate) fn chosen(&self) -> Vec<String> {
        self.selected.iter().rev().filter(|id| !id.starts_with("server/")).cloned().collect()
    }

    /// Packs available, then selected, in the order shown.
    #[cfg(test)]
    pub(crate) fn lists(&self) -> [&[String]; 2] {
        [&self.available, &self.selected]
    }

    /// Title and gray line of a pack.
    #[cfg(test)]
    pub(crate) fn card(&self, id: &str, lang: &rc_text::Lang) -> Option<(String, String)> {
        self.shown(id).map(|s| (plain(&s.entry.title, lang), plain(&s.desc, lang)))
    }

    /// Place to name once when a dropped pack could not be copied.
    pub(crate) fn take_copy_failure(&mut self) -> Option<String> {
        std::mem::take(&mut self.copy_failed).then(|| self.watch.dir().display().to_string())
    }

    /// Lists from the known packs: `selected` (display order) kept if it still exists. Read again, only
    /// the available packs show what their files now say: like in the game, a selected one keeps
    /// its description and its compatibility as first shown (its icon alone is read again).
    fn fill(&mut self, stack: &pack_stack::PackStack, selected: Vec<String>) {
        let mut shown = std::mem::take(&mut self.known);
        self.world_pack = stack.world;
        for p in &stack.known {
            let desc = gray(match p.source {
                Some(source) => Component::translate(
                    "pack.nameAndSource",
                    vec![
                        rc_text::Arg::Component(p.description.clone()),
                        rc_text::Arg::Component(Component::translate(source, vec![])),
                    ],
                ),
                None => p.description.clone(),
            });
            self.known.insert(p.id.clone(), Shown { entry: p.clone(), fixed: false, desc });
        }
        // Active server packs: at the head, fixed (last arrived on top).
        let mut server = Vec::new();
        for (i, path) in stack.server.iter().enumerate().rev() {
            let id = format!("server/{i:08X}");
            let entry = PackEntry {
                id: id.clone(),
                title: Component::translate("resourcePack.server.name", vec![]),
                description: Component::text(""),
                compat: Compat::Compatible,
                path: path.clone(),
                required: true,
                source: None,
                bottom: false,
            };
            let meta = rc_assets::packs::read_root(path, "pack.mcmeta").and_then(|b| rc_assets::packs::parse_meta(&b));
            let d = meta
                .and_then(|m| rc_client::status::json_component(&m.description))
                .unwrap_or_else(|| Component::text(""));
            let desc = gray(Component::translate(
                "pack.nameAndSource",
                vec![
                    rc_text::Arg::Component(d),
                    rc_text::Arg::Component(Component::translate(
                        if stack.world { "pack.source.world" } else { "pack.source.server" },
                        vec![],
                    )),
                ],
            ));
            self.known.insert(id.clone(), Shown { entry, fixed: true, desc });
            server.push(id);
        }
        for id in &selected {
            if let (Some(new), Some(old)) = (self.known.get_mut(id), shown.remove(id))
                && new.entry.path == old.entry.path
            {
                *new = old;
            }
        }
        self.selected = server;
        self.selected
            .extend(selected.into_iter().filter(|id| self.known.contains_key(id) && !id.starts_with("server/")));
        let mut avail: Vec<String> = stack.known.iter().map(|p| p.id.clone()).collect();
        avail.retain(|id| !self.selected.contains(id));
        self.available = avail;
        // Lists filled again: nothing chosen any more, like in the game.
        self.rows = [None, None];
    }

    /// Dropped files accepted: copied into the folder, the packs then read again at once, like the game.
    pub(crate) fn accept_drop(&mut self, lang: &rc_text::Lang, files: &[PathBuf], now: Instant) {
        let drop = drop_packs(lang, self.watch.dir(), files);
        if drop.packs {
            self.watch.changed_here(now);
        }
        self.copy_failed |= drop.failed;
        self.confirm = drop.notice.map(Confirm::Notice);
    }

    /// File dropped on the window: asked first (names listed).
    pub(crate) fn drop_file(&mut self, gui: &Gui, path: &Path) {
        if let Some(files) = dropped_files(&mut self.confirm, &mut self.dropping, path) {
            self.confirm = Some(drop_confirm(gui, files));
        }
    }

    fn shown(&self, id: &str) -> Option<&Shown> {
        self.known.get(id)
    }

    fn list(&self, side: Side) -> &Vec<String> {
        match side {
            Side::Available => &self.available,
            Side::Selected => &self.selected,
        }
    }

    /// Visible entries (search) of a list.
    fn visible(&self, side: Side, lang: &rc_text::Lang) -> Vec<String> {
        let needle = self.search_text.to_lowercase();
        self.list(side)
            .iter()
            .filter(|id| {
                needle.trim().is_empty()
                    || id.to_lowercase().contains(&needle)
                    || self.shown(id).is_some_and(|s| {
                        plain(&s.entry.title, lang).to_lowercase().contains(&needle)
                            || plain(&s.entry.description, lang).to_lowercase().contains(&needle)
                    })
            })
            .cloned()
            .collect()
    }

    fn list_x(&self, side: Side) -> i32 {
        list_left(self.size.0, side)
    }

    fn list_h(&self) -> i32 {
        self.size.1 - HEADER - FOOTER
    }

    fn max_scroll(&self, n: usize) -> f32 {
        (4 + TITLE_H + n as i32 * ENTRY_H + 4 - self.list_h()).max(0) as f32
    }

    /// Scroll bar of the list `side`, showing `n` packs.
    fn bar(&self, side: Side, n: usize) -> widgets::Bar {
        let content = 4 + TITLE_H + n as i32 * ENTRY_H + 4;
        widgets::Bar { x: self.list_x(side) + LIST_W - 6, y: HEADER, h: self.list_h(), content }
    }

    /// Left press at `m` on the scroll bar of a list: the bar is held, the list takes the focus.
    fn hold_bar(&mut self, m: (f32, f32), lang: &rc_text::Lang) -> bool {
        let Some(side) = self.list_at(m) else { return false };
        if !self.bar(side, self.visible(side, lang).len()).over(m) {
            return false;
        }
        self.panel.keyboard = false;
        self.focus_list(side);
        self.held_bar = Some((side, m.1));
        true
    }

    /// The mouse holding a scroll bar moves.
    fn drag_bar(&mut self, my: f32, lang: &rc_text::Lang) {
        let Some((side, last)) = self.held_bar else { return };
        self.held_bar = Some((side, my));
        let bar = self.bar(side, self.visible(side, lang).len());
        let scroll = &mut self.scroll[side as usize];
        *scroll = bar.dragged(f64::from(*scroll), last, my) as f32;
    }

    /// Top of the content of entry `i` (icon), on screen.
    fn entry_y(&self, side: Side, i: usize) -> i32 {
        let k = if side == Side::Available { 0 } else { 1 };
        HEADER + 4 + TITLE_H - self.scroll[k] as i32 + i as i32 * ENTRY_H + 2
    }

    /// Top of row `n` (0: title) in the scrolling content, and its height.
    fn row_span(n: usize) -> (i32, i32) {
        if n == 0 { (4, TITLE_H) } else { (4 + TITLE_H + (n as i32 - 1) * ENTRY_H, ENTRY_H) }
    }

    fn focus_list(&mut self, side: Side) {
        self.panel.focus_widget(if side == Side::Available { AVAILABLE } else { SELECTED });
    }

    /// The pack becomes the only chosen row and its list takes the focus, like after any change of
    /// the lists in the game.
    fn choose(&mut self, side: Side, id: &str) {
        self.rows = [None, None];
        self.rows[side as usize] = Some(Row::Pack(id.to_owned()));
        self.focus_list(side);
    }

    /// Scrolls the focused list to its chosen row: always if the last input is Tab or an arrow,
    /// otherwise only if it is cut.
    fn reveal(&mut self, lang: &rc_text::Lang) {
        let Some(side) = list_focus(&self.panel) else { return };
        let k = side as usize;
        let ids = self.visible(side, lang);
        let Some(n) = row_index(self.rows[k].as_ref(), &ids) else { return };
        let (top, h) = PackScreen::row_span(n);
        let (from, to) = (self.scroll[k] as i32, self.scroll[k] as i32 + self.list_h());
        if !self.panel.keyboard && top + 2 >= from && top + h - 2 <= to {
            return;
        }
        if top - 4 < from {
            self.scroll[k] = (top - 4) as f32;
        } else if top + h + 4 > to {
            self.scroll[k] = (top + h + 4 - self.list_h()) as f32;
        }
    }

    fn layout(&mut self, gui: &Gui) {
        let size = (gui.width as i32, gui.height as i32);
        if self.size == size {
            return;
        }
        let first = self.size.0 < 0;
        self.size = size;
        let t = |k: &str| tr(&gui.lang, k, &[]);
        let mut hint = chars(&t("gui.packSelection.search"));
        for c in &mut hint {
            c.style.italic = true;
            // Game search hint: gray (0xAAAAAA) italic.
            c.style.color = Some(0xAA_AAAA);
        }
        let mut field = TextField::new(hint);
        field.replace(self.search_text.chars().collect(), usize::MAX);
        let keyboard = self.panel.keyboard;
        // The focus survives a change of size.
        let focus = self.panel.focus.map(|i| self.panel.widgets[i].id).or_else(|| first.then_some(SEARCH));
        self.panel = Panel::new(components(size, field, &t("pack.openFolder"), &t("gui.done")));
        self.panel.keyboard = keyboard;
        if let Some(open) = self.panel.get_mut(OPEN_FOLDER) {
            open.set_tooltip(gui, &t("pack.folderInfo"));
        }
        if let Some(id) = focus {
            self.panel.focus_widget(id);
        }
        if let Some(Confirm::Incompatible(_, c) | Confirm::Drop(_, c) | Confirm::Notice(c)) = &mut self.confirm {
            c.layout(gui);
        }
    }

    /// Selection or removal: the pack joins the other list at its top, or at its end for a
    /// `vanilla` pack.
    pub(crate) fn toggle(&mut self, id: &str) {
        let bottom = self.shown(id).is_some_and(|s| s.entry.bottom);
        if let Some(i) = self.selected.iter().position(|x| x == id) {
            if self.shown(id).is_some_and(|s| s.entry.required || s.fixed) {
                return;
            }
            self.selected.remove(i);
            self.available.insert(if bottom { self.available.len() } else { 0 }, id.to_owned());
            self.choose(Side::Available, id);
        } else if let Some(i) = self.available.iter().position(|x| x == id) {
            self.available.remove(i);
            // Under the server's fixed packs.
            let fixed = self.selected.iter().take_while(|x| self.known.get(*x).is_some_and(|s| s.fixed)).count();
            self.selected.insert(if bottom { self.selected.len() } else { fixed }, id.to_owned());
            self.choose(Side::Selected, id);
        }
    }

    fn can_move(&self, id: &str, dir: i32) -> bool {
        let Some(i) = self.selected.iter().position(|x| x == id) else { return false };
        if self.shown(id).is_some_and(|s| s.fixed) {
            return false;
        }
        let j = i as i32 + dir;
        j >= 0 && (j as usize) < self.selected.len() && !self.shown(&self.selected[j as usize]).is_some_and(|s| s.fixed)
    }

    fn shift(&mut self, id: &str, dir: i32) {
        if self.can_move(id, dir)
            && let Some(i) = self.selected.iter().position(|x| x == id)
        {
            self.selected.swap(i, (i as i32 + dir) as usize);
            self.choose(Side::Selected, id);
        }
    }

    /// Selection requested: incompatible pack → confirmation first.
    fn ask_select(&mut self, gui: &Gui, id: &str) {
        let Some(s) = self.shown(id) else { return };
        if s.entry.compat.ok() {
            self.toggle(id);
            return;
        }
        let t = |k: &str| tr(&gui.lang, k, &[]);
        let mut c = Column::new(
            Component::translate("pack.incompatible.confirm.title", vec![]),
            Component::translate(format!("pack.incompatible.confirm.{}", s.entry.compat.key()), vec![]),
            vec![(YES, t("gui.yes"), 150), (NO, t("gui.no"), 150)],
            20,
            0,
        );
        c.layout(gui);
        self.confirm = Some(Confirm::Incompatible(id.to_owned(), c));
    }

    /// List under the mouse.
    fn list_at(&self, m: (f32, f32)) -> Option<Side> {
        if m.1 < HEADER as f32 || m.1 >= (self.size.1 - FOOTER) as f32 {
            return None;
        }
        [Side::Available, Side::Selected].into_iter().find(|&side| {
            let x = self.list_x(side);
            m.0 >= x as f32 && m.0 < (x + LIST_W) as f32
        })
    }

    /// Pack under the mouse: list, id, position relative to the icon.
    fn hit(&self, m: (f32, f32), lang: &rc_text::Lang) -> Option<(Side, String, f32, f32)> {
        let side = self.list_at(m)?;
        let ids = self.visible(side, lang);
        if self.bar(side, ids.len()).over(m) {
            return None;
        }
        for (i, id) in ids.iter().enumerate() {
            let (cx, cy) = (self.list_x(side) + 2, self.entry_y(side, i));
            if m.1 >= (cy - 2) as f32 && m.1 < (cy - 2 + ENTRY_H) as f32 {
                return Some((side, id.clone(), m.0 - cx as f32, m.1 - cy as f32));
            }
        }
        None
    }

    /// Click in the list `side`; true if a pack is under the mouse.
    fn press(&mut self, gui: &Gui, side: Side, m: (f32, f32)) -> bool {
        self.panel.keyboard = false;
        let Some((_, id, rx, ry)) = self.hit(m, &gui.lang) else {
            let (top, h) = PackScreen::row_span(0);
            let y = m.1 - (HEADER + top) as f32 + self.scroll[side as usize].floor();
            if (0.0..h as f32).contains(&y) {
                self.rows[side as usize] = Some(Row::Title);
                self.focus_list(side);
                self.reveal(&gui.lang);
            }
            return false;
        };
        self.rows[side as usize] = Some(Row::Pack(id.clone()));
        self.focus_list(side);
        self.press_icon(gui, side, &id, rx, ry);
        self.reveal(&gui.lang);
        // The clicked list has the focus, even when the pack has just left it for the other one.
        self.focus_list(side);
        true
    }

    fn press_icon(&mut self, gui: &Gui, side: Side, id: &str, rx: f32, ry: f32) {
        let Some(s) = self.shown(id) else { return };
        if s.fixed && s.entry.required {
            return;
        }
        let on_icon = (0.0..32.0).contains(&rx) && (0.0..32.0).contains(&ry);
        if !on_icon {
            return;
        }
        match side {
            Side::Available => self.ask_select(gui, id),
            Side::Selected => {
                if rx < 16.0 {
                    if !s.entry.required {
                        self.toggle(id);
                    }
                } else if ry < 16.0 {
                    self.shift(id, -1);
                } else {
                    self.shift(id, 1);
                }
            }
        }
    }

    /// Pack icon: slot written at the next draw (reading of `pack.png`).
    fn icon_slot(&mut self, id: &str) -> Option<usize> {
        if let Some(s) = self.icons.get(id) {
            return *s;
        }
        let used = self.icons.values().flatten().count();
        let slot = (used < rc_assets::gui::PACK_ICON_SLOTS)
            .then(|| self.shown(id).and_then(|s| rc_assets::packs::read_root(&s.entry.path, "pack.png")))
            .flatten()
            .and_then(|png| icon_rgba(&png))
            .map(|rgba| {
                self.uploads.push((used, rgba));
                used
            });
        self.icons.insert(id.to_owned(), slot);
        slot
    }

    /// Sentence on the shaders of the pack whose name is at the position `hover` (see [`Self::hit`]), in the language of
    /// code `code`; `None` until its files have been looked at.
    fn shader_note(
        &mut self,
        (_, id, x, y): &(Side, String, f32, f32),
        m: &dyn rc_text::Metrics,
        lang: &rc_text::Lang,
        code: &str,
    ) -> Option<String> {
        let search = self.shader_case?;
        let s = self.known.get(id)?;
        // Icon and description, then the packs that come with the game.
        if *x < 34.0 || !(0.0..11.0).contains(y) || s.entry.source.is_some() {
            return None;
        }
        let answer = self.shader_cases.entry(id.clone()).or_insert_with(|| {
            let answer = Arc::new(OnceLock::new());
            let (to, path) = (answer.clone(), s.entry.path.clone());
            let look = move || _ = to.set(search(&path));
            let _ = std::thread::Builder::new().name("pack-shaders".into()).spawn(look);
            answer
        });
        let case = (*answer.get()?)?;
        let owner = match (s.fixed, self.world_pack) {
            (true, true) => warning::Owner::World,
            (true, false) => warning::Owner::Server,
            (false, _) => warning::Owner::player(&s.entry.title, m, lang),
        };
        Some(warning::text(case, &owner, code).1)
    }

    /// Input of the screen; true once it is left: "Done" and Escape both keep the lists as shown.
    pub(crate) fn input(&mut self, gui: &Gui, i: &Input<'_>) -> bool {
        self.layout(gui);
        self.dropping = false;
        if self.confirm.is_some() {
            self.confirm_input(gui, i);
            return false;
        }
        let mut ev = Vec::new();
        match i {
            Input::Motion(m) => {
                self.drag_bar(m.1, &gui.lang);
                self.panel.motion(*m, &mut ev);
            }
            Input::Press(m, 0, _) if self.hold_bar(*m, &gui.lang) => {}
            Input::Press(m, 0, _) => {
                if let Some(side) = self.list_at(*m) {
                    let on_pack = self.press(gui, side, *m);
                    self.panel.clicks += u32::from(on_pack);
                } else {
                    let list = list_focus(&self.panel);
                    self.panel.press(*m, 0, false, &mut ev);
                    // A click on nothing leaves the focus to the list.
                    if self.panel.focus.is_none()
                        && let Some(side) = list
                    {
                        self.focus_list(side);
                    }
                }
            }
            Input::Press(..) => {}
            Input::Release => {
                self.held_bar = None;
                self.panel.release(&mut ev);
            }
            Input::Wheel(m, dy) => {
                let side = if m.0 < (self.size.0 / 2) as f32 { 0 } else { 1 };
                self.scroll[side] = (f64::from(self.scroll[side]) - dy * f64::from(ENTRY_H) / 2.0) as f32;
            }
            Input::Key(KeyCode::Escape, _) => return true,
            Input::Key(k, mods) => {
                let packs = [Side::Available, Side::Selected].map(|side| self.visible(side, &gui.lang));
                match keyboard(&mut self.panel, &mut self.rows, &packs, *k, *mods, &mut ev) {
                    Some(PackKey::Toggle(id)) if self.available.contains(&id) => self.ask_select(gui, &id),
                    Some(PackKey::Toggle(id)) => self.toggle(&id),
                    Some(PackKey::Move(id, dir)) => self.shift(&id, dir),
                    None => {}
                }
                self.reveal(&gui.lang);
            }
            Input::Typed(t) => self.panel.typed(t, &mut ev),
        }
        for e in &ev {
            match e {
                Event::Press(OPEN_FOLDER) => {
                    let _ = std::fs::create_dir_all(self.watch.dir());
                    crate::links::open_dir(self.watch.dir());
                }
                Event::Edit(SEARCH) => {
                    if let Some(Widget { kind: Kind::Field(f), .. }) = self.panel.get(SEARCH) {
                        self.search_text = f.value();
                    }
                    self.scroll = [0.0; 2];
                    // Lists filled again: nothing chosen any more, like in the game.
                    self.rows = [None, None];
                }
                _ => {}
            }
        }
        ev.contains(&Event::Press(DONE))
    }

    /// Input of the open confirmation, the only one to receive it; Escape is "No", or "Back".
    fn confirm_input(&mut self, gui: &Gui, i: &Input<'_>) {
        let Some(Confirm::Incompatible(_, c) | Confirm::Drop(_, c) | Confirm::Notice(c)) = &mut self.confirm else {
            return;
        };
        c.layout(gui);
        let (ev, escape) = feed(&mut c.panel, i);
        self.panel.clicks += std::mem::take(&mut c.panel.clicks);
        if matches!(self.confirm, Some(Confirm::Notice(_))) {
            if crate::symlink_notice::handle(&ev, escape) {
                self.confirm = None;
            }
            return;
        }
        let yes = ev.contains(&Event::Press(YES));
        if !(yes || escape || ev.contains(&Event::Press(NO))) {
            return;
        }
        match self.confirm.take() {
            Some(Confirm::Incompatible(id, _)) if yes => {
                self.toggle(&id);
                self.reveal(&gui.lang);
            }
            Some(Confirm::Drop(files, _)) if yes => self.accept_drop(&gui.lang, &files, Instant::now()),
            _ => {}
        }
    }

    pub(crate) fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>) {
        self.layout(gui);
        // A question takes the place of the screen, like in the game.
        if let Some(Confirm::Incompatible(_, c) | Confirm::Drop(_, c) | Confirm::Notice(c)) = &mut self.confirm {
            return c.draw(gui, q, o, mouse, 0.0);
        }
        self.mouse = mouse;
        gui.next_layer();
        widgets::menu_background(gui, o.i("menuBackgroundBlurriness"), self.inworld);
        gui.next_layer();
        let (w, h) = self.size;
        let (title, drop) =
            (chars(&tr(&gui.lang, self.title, &[])), chars(&tr(&gui.lang, "pack.dropInfo", &[])));
        widgets::centered(gui, q, &title, w / 2, 4, 0xffff_ffff);
        widgets::centered(gui, q, &drop, w / 2, 17, 0xffaa_aaaa);
        let hover = mouse.and_then(|m| self.hit(m, &gui.lang));
        for side in [Side::Available, Side::Selected] {
            self.draw_list(gui, q, side, hover.as_ref());
            let held = self.held_bar.is_some_and(|(s, _)| s == side);
            self.bar(side, self.visible(side, &gui.lang).len()).cursor(mouse.filter(|_| self.confirm.is_none()), held);
        }
        // Header and footer separators over the full width.
        let (head, foot) = if self.inworld {
            ("bg/inworld_header_separator", "bg/inworld_footer_separator")
        } else {
            ("bg/header_separator", "bg/footer_separator")
        };
        gui.sprite_tiled(head, 0.0, (HEADER - 2) as f32, w as f32, HEADER as f32, 32.0, 2.0, 0.0, 0.0);
        gui.sprite_tiled(foot, 0.0, (h - FOOTER) as f32, w as f32, (h - FOOTER + 2) as f32, 32.0, 2.0, 0.0, 0.0);
        self.panel.draw(gui, q, mouse, 0.0);
        if let (Some(hover), Some(m)) = (&hover, mouse)
            && self.panel.tooltip_target(mouse).is_none()
            && let Some(note) = self.shader_note(hover, gui, &gui.lang, o.s("lang"))
        {
            let lines = rc_text::wrap(gui, &chars(&note), 170.0);
            let row = (self.list_x(hover.0), (m.1 - hover.3) as i32 - 2, LIST_W, ENTRY_H);
            widgets::draw_tooltip(gui, q, &lines, row, mouse);
        }
        for (slot, rgba) in self.uploads.drain(..) {
            gui.write_sprite(q, &format!("dyn/pack_icon/{slot}"), (64, 64), &rgba);
        }
    }

    fn draw_list(&mut self, gui: &mut Gui, q: &wgpu::Queue, side: Side, hover: Option<&(Side, String, f32, f32)>) {
        let x = self.list_x(side);
        let (y0, y1) = (HEADER, self.size.1 - FOOTER);
        let ids = self.visible(side, &gui.lang);
        let k = if side == Side::Available { 0 } else { 1 };
        self.scroll[k] = self.scroll[k].clamp(0.0, self.max_scroll(ids.len()));
        let bg = if self.inworld { "bg/inworld_menu_list_background" } else { "bg/menu_list_background" };
        let (fx0, fx1) = (x as f32, (x + LIST_W) as f32);
        gui.sprite_tiled(bg, fx0, y0 as f32, fx1, y1 as f32, 32.0, 32.0, fx1, y1 as f32 + self.scroll[k].floor());
        gui.set_clip(Some([fx0, y0 as f32, fx1, y1 as f32]));
        // List title (underlined bold), in the scrolling content.
        let title = if side == Side::Available { "pack.available.title" } else { "pack.selected.title" };
        let mut tc = chars(&tr(&gui.lang, title, &[]));
        for c in &mut tc {
            c.style.bold = true;
            c.style.underlined = true;
        }
        let ty = y0 + 4 - self.scroll[k] as i32 + (TITLE_H - 9) / 2 + 1;
        let scrollable = self.max_scroll(ids.len()) > 0.0;
        let list_focused = list_focus(&self.panel) == Some(side);
        // Outline of the chosen row, white when the list has the focus.
        let outline = |gui: &mut Gui, t0: i32, h: i32| {
            let (a, b) = (x as f32, (x + LIST_W - if scrollable { 6 } else { 0 }) as f32);
            let (t0, t1) = (t0 as f32, (t0 + h) as f32);
            gui.fill(a, t0, b, t1, crate::widgets::selection_outline(list_focused));
            gui.fill(a + 1.0, t0 + 1.0, b - 1.0, t1 - 1.0, 0xff00_0000);
        };
        if self.rows[k] == Some(Row::Title) {
            outline(gui, y0 + 4 - self.scroll[k] as i32, TITLE_H);
        }
        widgets::centered(gui, q, &tc, x + LIST_W / 2, ty, 0xffff_ffff);
        for (i, id) in ids.iter().enumerate() {
            let cy = self.entry_y(side, i);
            if cy + ENTRY_H < y0 || cy - 2 > y1 {
                continue;
            }
            let cx = x + 2;
            let Some(s) = self.shown(id).cloned() else { continue };
            let chosen = matches!(&self.rows[k], Some(Row::Pack(r)) if r == id);
            if chosen {
                outline(gui, cy - 2, ENTRY_H);
            }
            if !s.entry.compat.ok() {
                gui.fill(
                    (cx - 1) as f32,
                    (cy - 1) as f32,
                    (cx + LIST_W - 4 + 1) as f32,
                    (cy + 32 + 1) as f32,
                    0xff77_0000,
                );
            }
            match self.icon_slot(id) {
                Some(slot) => {
                    gui.sprite(&format!("dyn/pack_icon/{slot}"), cx as f32, cy as f32, 32.0, 32.0, 0xffff_ffff)
                }
                None => gui.sprite("tex/misc/unknown_pack", cx as f32, cy as f32, 32.0, 32.0, 0xffff_ffff),
            }
            let hovered = hover.is_some_and(|h| h.0 == side && h.1 == *id);
            let overlay = !(s.fixed && s.entry.required) && (hovered || chosen && list_focused);
            let mut name = styled(&s.entry.title, &gui.lang);
            let mut desc = styled(&s.desc, &gui.lang);
            if overlay {
                gui.fill(cx as f32, cy as f32, (cx + 32) as f32, (cy + 32) as f32, 0xa090_9090);
                if !s.entry.compat.ok() {
                    name = chars(&tr(&gui.lang, "pack.incompatible", &[]));
                    desc = styled(
                        &gray(Component::translate(format!("pack.incompatible.{}", s.entry.compat.key()), vec![])),
                        &gui.lang,
                    );
                }
                let (rx, ry) = hover.filter(|h| h.0 == side && h.1 == *id).map_or((-1.0, -1.0), |h| (h.2, h.3));
                let inside = |x0: f32, y0: f32, x1: f32, y1: f32| rx >= x0 && rx < x1 && ry >= y0 && ry < y1;
                let spr = |gui: &mut Gui, base: &str, hl: bool| {
                    let n = if hl {
                        format!("transferable_list/{base}_highlighted")
                    } else {
                        format!("transferable_list/{base}")
                    };
                    gui.sprite(&n, cx as f32, cy as f32, 32.0, 32.0, 0xffff_ffff);
                    widgets::button_cursor(hl, true);
                };
                if side == Side::Available {
                    spr(gui, "select", inside(0.0, 0.0, 32.0, 32.0));
                } else {
                    if !s.entry.required {
                        spr(gui, "unselect", inside(0.0, 0.0, 16.0, 32.0));
                    }
                    if self.can_move(id, -1) {
                        spr(gui, "move_up", inside(16.0, 0.0, 32.0, 16.0));
                    }
                    if self.can_move(id, 1) {
                        spr(gui, "move_down", inside(16.0, 16.0, 32.0, 32.0));
                    }
                }
            }
            let max = DESC_W - if scrollable { 6.0 } else { 0.0 };
            let tx = (cx + 34) as f32;
            // Name cut with "...", like the game (and not cut sharply by the clipping).
            let (name, lines) = entry_text(gui, &name, &desc, max);
            gui.text(q, &name, tx, (cy + 1) as f32, 0xffff_ffff, true, 0);
            for (j, line) in lines.iter().enumerate() {
                gui.text(q, line, tx, (cy + 12 + 9 * j as i32) as f32, 0xff80_8080, true, 0);
            }
        }
        gui.set_clip(None);
        // List separators and scrollbar.
        let max = self.max_scroll(ids.len());
        if max > 0.0 {
            let lh = self.list_h();
            let content = (lh + max as i32).max(1);
            let bar_h = (lh * lh / content).clamp(32, (lh - 8).max(32));
            let bx = (x + LIST_W - 6) as f32;
            gui.sprite("widget/scroller_background", bx, y0 as f32, 6.0, lh as f32, 0xffff_ffff);
            let by = y0 + (self.scroll[k] * (lh - bar_h) as f32 / max) as i32;
            gui.sprite("widget/scroller", bx, by as f32, 6.0, bar_h as f32, 0xffff_ffff);
        }
    }
}

impl App {
    /// "High Contrast" of the accessibility options switched: its pack added on top or removed,
    /// choices written, resources reloaded when the list changed, like the game.
    pub(crate) fn switch_high_contrast_pack(&mut self, on: bool) {
        if !self.packs.stack.set_high_contrast(on) {
            return;
        }
        let changed = self.packs.stack.write_options(&mut self.options);
        self.save_options();
        if changed {
            self.reload_resources();
        }
    }

    /// "Resource Packs…" of the options.
    pub(crate) fn open_pack_screen(&mut self) {
        let watch = FolderWatch::new(pack_stack::pack_dir(), Instant::now());
        let mut screen = PackScreen::new(&self.packs.stack, watch, "resourcePack.title", self.front.in_world);
        self.packs.stack.rescan();
        self.menus.high_contrast_pack = self.packs.stack.get(crate::pack_stack::HIGH_CONTRAST).is_some();
        screen.reread(&self.packs.stack);
        screen.shader_case = Some(warning::case_of_pack);
        self.packs.screen = Some(Box::new(screen));
    }

    /// Packs screen closed, if it is open: choices saved, reload if the list changed (§ 4).
    pub(crate) fn close_pack_screen(&mut self) {
        let Some(s) = self.packs.screen.take() else { return };
        self.menus.returned(s.panel.keyboard);
        let chosen = s.chosen();
        // High contrast: the option follows the presence of the pack.
        let hc = chosen.iter().any(|x| x == crate::pack_stack::HIGH_CONTRAST);
        if hc != s.initial.iter().any(|x| x == crate::pack_stack::HIGH_CONTRAST) {
            self.options.set("highContrast", Val::B(hc));
        }
        self.packs.stack.selected = chosen;
        let changed = self.packs.stack.write_options(&mut self.options);
        self.save_options();
        eprintln!("resource packs chosen: {:?}", self.packs.stack.selected);
        if changed {
            self.reload_resources();
        }
    }

    /// Packs screen frame: folder watching.
    pub(crate) fn pack_screen_tick(&mut self) {
        let Some(s) = &mut self.packs.screen else { return };
        if s.due(Instant::now()) {
            self.packs.stack.rescan();
            s.reread(&self.packs.stack);
        }
    }

    /// Input of the packs screen; true if consumed (all input is when it is
    /// open; redraw, size, focus and cursor go to the rest of the application).
    pub(crate) fn pack_screen_window_event(&mut self, event: &WindowEvent) -> bool {
        self.pack_screen_input(classify(event))
    }

    /// Simulated left click at the mouse position (`RUSTCRAFT_MENUCLICKS` demo).
    pub(crate) fn pack_screen_click(&mut self) -> bool {
        self.pack_screen_input(In::Press) && self.pack_screen_input(In::Release)
    }

    fn pack_screen_input(&mut self, input: In<'_>) -> bool {
        if self.packs.screen.is_none() {
            return false;
        }
        let mouse = self.gui_mouse();
        let Some(r) = &self.renderer else { return true };
        let gui = &r.gui;
        let Some(s) = &mut self.packs.screen else { return true };
        let mut give = |i: Input<'_>| s.input(gui, &i);
        let done = match input {
            In::Motion => mouse.is_some_and(|m| give(Input::Motion(m))),
            In::Press => mouse.is_some_and(|m| give(Input::Press(m, 0, false))),
            In::Release => give(Input::Release),
            In::Wheel(delta) => mouse.is_some_and(|m| give(Input::Wheel(m, crate::keys::wheel_offsets(delta).1))),
            In::Key(event) => match crate::widgets::edit_key(event, self.mods) {
                Some(k) => {
                    give(Input::Key(k, self.mods))
                        || crate::widgets::typed_text(event, self.mods).is_some_and(|t| give(Input::Typed(t)))
                }
                None => false,
            },
            In::Text(t) => give(Input::Typed(t)),
            In::Drop(path) => {
                s.drop_file(gui, path);
                false
            }
            In::Swallow => {
                s.dropping = false;
                false
            }
            // Redraw, size, focus, cursor…: to the rest of the application.
            In::PassOn => return false,
        };
        self.front.clicks += std::mem::take(&mut s.panel.clicks);
        if let Some(place) = s.take_copy_failure() {
            let (title, message) = copy_failure(place);
            self.toasts.system(gui, &title, Some(&message), 5000.0);
        }
        if done {
            self.close_pack_screen();
        }
        // The rest of the application follows the mouse too.
        !matches!(input, In::Motion)
    }

    /// Mouse-less demo: `RUSTCRAFT_PACKSCREEN=<s>` opens the screen after `s`
    /// seconds, selects all the packs of the folder one second later, then "Done"
    /// one second after that.
    pub(crate) fn pack_screen_test(&mut self) {
        let Some(at) = rc_data::env_str!("RUSTCRAFT_PACKSCREEN").and_then(|v| v.parse::<f64>().ok()) else { return };
        let t = self.started.elapsed().as_secs_f64();
        let step = &mut self.packs.screen_test;
        if *step == 0 && t >= at {
            *step = 1;
            self.open_pack_screen();
        } else if *step == 1 && t >= at + 1.5 {
            *step = 2;
            if let Some(s) = &mut self.packs.screen {
                let files: Vec<String> = s.available.iter().filter(|x| x.starts_with("file/")).cloned().collect();
                for id in files {
                    s.toggle(&id);
                }
                if let Some(id) = s.selected.first().cloned() {
                    s.choose(Side::Selected, &id);
                }
            }
        } else if *step == 2 && t >= at + 3.0 {
            *step = 3;
            self.close_pack_screen();
        }
    }
}

/// Drawing of the open screen (called by `Packs::draw`).
pub(crate) fn draw(screen: &mut PackScreen, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>) {
    screen.draw(gui, q, o, mouse);
}

/// Files to confirm once `path` is dropped. The window reports each dropped file on its own: while
/// they keep coming (`dropping`: set here, cleared by any other input), they join the confirmation
/// already open, since the game receives one drop as a single list; a later drop onto an open
/// confirmation is ignored whole, like in the game (`None`).
fn dropped_files(confirm: &mut Option<Confirm>, dropping: &mut bool, path: &std::path::Path) -> Option<Vec<PathBuf>> {
    let files = match confirm {
        None => Some(vec![path.to_path_buf()]),
        Some(Confirm::Drop(files, _)) if *dropping => {
            let mut files = std::mem::take(files);
            files.push(path.to_path_buf());
            Some(files)
        }
        Some(_) => None,
    };
    // A refused file does not let in the next ones of its drop.
    *dropping = files.is_some();
    files
}

/// Confirmation of the copy of dropped files, listing their names.
fn drop_confirm(gui: &Gui, files: Vec<PathBuf>) -> Confirm {
    let t = |k: &str| tr(&gui.lang, k, &[]);
    let names = files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>().join(", ");
    let mut c = Column::new(
        Component::translate("pack.dropConfirm", vec![]),
        Component::text(names),
        vec![(YES, t("gui.yes"), 150), (NO, t("gui.no"), 150)],
        20,
        0,
    );
    c.layout(gui);
    Confirm::Drop(files, c)
}

/// What became of dropped files.
struct Dropped {
    /// Packs were found and copied, as far as they could be.
    packs: bool,
    /// One of them could not be copied whole.
    failed: bool,
    notice: Option<Column>,
}

/// Dropped files accepted ("Yes"): each entry examined as a pack (links checked).
/// A refused link: warning, nothing copied. Otherwise the packs are copied into `dir` (under
/// the name of their target for an allowed link), one that fails not stopping the others, and the
/// other entries are reported: an allowed link also counts among them, like in the game.
fn drop_packs(lang: &rc_text::Lang, dir: &Path, files: &[PathBuf]) -> Dropped {
    let allow = crate::servers::allowed_symlinks();
    let mut refused = Vec::new();
    let mut packs: Vec<PathBuf> = Vec::new();
    for f in files {
        match allow.pack_entry(f, &mut refused) {
            Ok(Some(p)) => packs.push(p),
            Ok(None) => eprintln!("drop: {} does not look like a pack", f.display()),
            Err(e) => eprintln!("drop: {} unreadable: {e}", f.display()),
        }
    }
    if !refused.is_empty() {
        for r in &refused {
            eprintln!("drop: symbolic link refused {} -> {}", r.link.display(), r.target.display());
        }
        return Dropped { packs: false, failed: false, notice: Some(crate::symlink_notice::column(lang, false)) };
    }
    let mut failed = false;
    for p in &packs {
        let Some(name) = p.file_name() else { continue };
        failed |= !copy_pack(p, &dir.join(name));
    }
    let left: Vec<String> = files
        .iter()
        .filter(|f| !packs.contains(f))
        .filter_map(|f| f.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    let done = Dropped { packs: !packs.is_empty(), failed, notice: None };
    if left.is_empty() {
        return done;
    }
    let c = Column::new(
        Component::translate("pack.dropRejected.title", vec![]),
        Component::translate("pack.dropRejected.message", vec![rc_text::Arg::Text(left.join(", "))]),
        vec![(crate::symlink_notice::BACK, tr(lang, "gui.back", &[]), 150)],
        20,
        20,
    );
    Dropped { notice: Some(c), ..done }
}

/// Dropped pack copied like the game: what is already there is never written over, and a file that
/// fails does not stop the others. False if one failed.
pub(crate) fn copy_pack(from: &Path, to: &Path) -> bool {
    let mut whole = true;
    let copied = crate::create_world::copy_tree(from, to, &mut |path, e| {
        eprintln!("dropped pack {}: {e}", path.display());
        whole = false;
        Ok(())
    });
    copied.is_ok() && whole
}

/// Normalized input of the screen (window or demo).
enum In<'a> {
    Motion,
    Press,
    Release,
    Key(&'a winit::event::KeyEvent),
    /// Text committed by the IME (typing without a key).
    Text(&'a str),
    Wheel(&'a MouseScrollDelta),
    Drop(&'a PathBuf),
    /// Input with no effect here, but kept.
    Swallow,
    /// Not an input: to the rest of the application.
    PassOn,
}

fn classify(e: &WindowEvent) -> In<'_> {
    match e {
        WindowEvent::CursorMoved { .. } => In::Motion,
        WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => In::Press,
        WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => In::Release,
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => In::Key(event),
        WindowEvent::MouseWheel { delta, .. } => In::Wheel(delta),
        WindowEvent::DroppedFile(p) => In::Drop(p),
        WindowEvent::Ime(_) => crate::ime::commit(e).map_or(In::Swallow, In::Text),
        WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } => In::Swallow,
        _ => In::PassOn,
    }
}

#[cfg(test)]
mod reread_tests;
#[cfg(test)]
mod tests_ecarts_sh06;

#[cfg(test)]
mod tests {
    use super::*;

    /// Each character advances by 6, "." by 2.
    struct Fake;
    impl rc_text::Metrics for Fake {
        fn advance(&self, _font: &str, c: char) -> (f32, f32) {
            (if c == '.' { 2.0 } else { 6.0 }, 1.0)
        }
    }

    fn plain(v: &[StyledChar]) -> String {
        v.iter().map(|c| c.c).collect()
    }

    /// Name too long: "..." at the end (the old code cut it sharply); description of more than
    /// two lines: the second ends with "...".
    #[test]
    fn long_names_and_descriptions_end_with_dots() {
        let name = chars("abcdefghijklmnopqrstuvwxyzabcdef");
        let desc = chars("aaaa bbbb cccc dddd eeee ffff");
        // 60 wide: 54 for the name ("..." = 6) → 9 letters; description: 2 words per line
        // ("aaaa bbbb" = 54).
        let (n, lines) = entry_text(&Fake, &name, &desc, 60.0);
        assert_eq!(plain(&n), "abcdefghi...");
        assert_eq!(lines.len(), 2);
        assert_eq!(plain(&lines[0]), "aaaa bbbb");
        // Second line "cccc dddd" (54): cut to 54 − 6 = 48 → 8 characters, then "...".
        assert_eq!(plain(&lines[1]), "cccc ddd...");
        // Short enough: nothing is cut.
        let (n, lines) = entry_text(&Fake, &chars("abc"), &chars("aaaa bbbb"), 60.0);
        assert_eq!(plain(&n), "abc");
        assert_eq!(lines.iter().map(|l| plain(l)).collect::<Vec<_>>(), ["aaaa bbbb"]);
    }

    fn column() -> Column {
        Column::new(Component::text(""), Component::text(""), Vec::new(), 0, 0)
    }

    /// Two packs dropped together arrive as two events: the second one used to be thrown away by the
    /// open confirmation. It now joins it; a drop made later onto that confirmation is still ignored,
    /// every file of it (its second file used to join, without the first).
    #[test]
    fn files_of_one_drop_join_the_open_confirmation() {
        let [a, b, c, d] = ["a.zip", "b.zip", "c.zip", "d.zip"].map(PathBuf::from);
        let (mut confirm, mut dropping) = (None, false);
        let first = dropped_files(&mut confirm, &mut dropping, &a).expect("first file opens the confirmation");
        assert_eq!(first, std::slice::from_ref(&a));
        confirm = Some(Confirm::Drop(first, column()));
        let both = dropped_files(&mut confirm, &mut dropping, &b).expect("same drop");
        assert_eq!(both, [a.clone(), b.clone()]);
        confirm = Some(Confirm::Drop(both, column()));
        // Any other input, such as a mouse move, ends the drop.
        dropping = false;
        assert!(dropped_files(&mut confirm, &mut dropping, &c).is_none(), "later drop ignored");
        assert!(dropped_files(&mut confirm, &mut dropping, &d).is_none(), "its second file too");
        assert!(matches!(&confirm, Some(Confirm::Drop(f, _)) if *f == [a.clone(), b.clone()]), "open list kept");
        let mut notice = Some(Confirm::Notice(column()));
        assert!(dropped_files(&mut notice, &mut true, &a).is_none());
    }

    /// A pack dropped from the packs folder itself: copying it onto itself must leave it whole (it
    /// failed on Windows and emptied the file elsewhere); a new target is still written, an older
    /// pack of the same name is not.
    #[test]
    fn pack_already_in_the_folder_is_left_alone() {
        let root =
            rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-screen-same-{}", std::process::id())));
        std::fs::create_dir_all(&root).unwrap();
        let zip = root.join("p.zip");
        std::fs::write(&zip, b"zip bytes").unwrap();
        assert!(copy_pack(&zip, &zip), "same file: nothing to do");
        assert_eq!(std::fs::read(&zip).unwrap(), b"zip bytes");
        let dir = root.join("folder");
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("pack.mcmeta"), b"{}").unwrap();
        std::fs::write(dir.join("assets").join("x.txt"), b"x").unwrap();
        assert!(copy_pack(&dir, &dir), "same folder: nothing to do");
        assert_eq!(std::fs::read(dir.join("pack.mcmeta")).unwrap(), b"{}");
        assert_eq!(std::fs::read(dir.join("assets").join("x.txt")).unwrap(), b"x");
        let copy = root.join("copy");
        assert!(copy_pack(&dir, &copy));
        assert_eq!(std::fs::read(copy.join("assets").join("x.txt")).unwrap(), b"x");
        assert!(copy_pack(&zip, &root.join("q.zip")));
        assert_eq!(std::fs::read(root.join("q.zip")).unwrap(), b"zip bytes");
        // Same name, other content: the game leaves the files there, adds the missing ones and
        // reports the failure.
        std::fs::write(copy.join("pack.mcmeta"), b"older").unwrap();
        std::fs::remove_file(copy.join("assets").join("x.txt")).unwrap();
        assert!(!copy_pack(&dir, &copy));
        assert_eq!(std::fs::read(copy.join("pack.mcmeta")).unwrap(), b"older");
        assert_eq!(std::fs::read(copy.join("assets").join("x.txt")).unwrap(), b"x");
    }

    /// Screen as opened (search focused): `a` and `b` available, `c` selected.
    fn opened() -> (Panel, [Option<Row>; 2], [Vec<String>; 2]) {
        let mut panel = Panel::new(components((480, 300), TextField::new(Vec::new()), "", ""));
        panel.screen = (480, 300);
        panel.focus_widget(SEARCH);
        (panel, [None, None], [vec!["a".into(), "b".into()], vec!["c".into()]])
    }

    fn focused(panel: &Panel) -> u32 {
        panel.widgets[panel.focus.expect("something has the focus")].id
    }

    fn pack(id: &str) -> Option<Row> {
        Some(Row::Pack(id.into()))
    }

    const SHIFT: ModifiersState = ModifiersState::SHIFT;
    const PLAIN: ModifiersState = ModifiersState::empty();

    /// Without a mouse no key reached the lists. Tab now goes search, available, selected, buttons,
    /// entering a list by its title; the packs are then chosen, removed and moved from the keyboard.
    #[test]
    fn tab_enters_the_lists_between_the_search_and_the_buttons() {
        let (mut p, mut rows, packs) = opened();
        let mut ev = Vec::new();
        let mut key = |p: &mut Panel, rows: &mut _, k, mods| keyboard(p, rows, &packs, k, mods, &mut ev);
        assert_eq!(key(&mut p, &mut rows, KeyCode::Tab, PLAIN), None);
        assert_eq!((focused(&p), &rows), (AVAILABLE, &[Some(Row::Title), None]));
        // The title is not a pack: nothing to validate.
        assert_eq!(key(&mut p, &mut rows, KeyCode::Enter, PLAIN), None);
        assert_eq!(key(&mut p, &mut rows, KeyCode::ArrowDown, PLAIN), None);
        assert_eq!(rows[0], pack("a"));
        assert_eq!(key(&mut p, &mut rows, KeyCode::Enter, PLAIN), Some(PackKey::Toggle("a".into())));
        // The list left by Tab remembers its row.
        key(&mut p, &mut rows, KeyCode::Tab, PLAIN);
        assert_eq!((focused(&p), &rows), (SELECTED, &[pack("a"), Some(Row::Title)]));
        key(&mut p, &mut rows, KeyCode::ArrowDown, PLAIN);
        assert_eq!(key(&mut p, &mut rows, KeyCode::ArrowUp, SHIFT), Some(PackKey::Move("c".into(), -1)));
        key(&mut p, &mut rows, KeyCode::Tab, SHIFT);
        assert_eq!((focused(&p), &rows), (AVAILABLE, &[pack("a"), pack("c")]));
        key(&mut p, &mut rows, KeyCode::Tab, SHIFT);
        assert_eq!(focused(&p), SEARCH);
    }

    /// Search typed, or a clicked pack switched by Enter: the mouse is still the last input. Tab and
    /// the arrows change that, those that only walk the rows of a list included.
    #[test]
    fn only_tab_and_the_arrows_make_the_keyboard_the_last_input() {
        let (mut p, mut rows, packs) = opened();
        let mut ev = Vec::new();
        keyboard(&mut p, &mut rows, &packs, KeyCode::KeyA, PLAIN, &mut ev);
        assert!(!p.keyboard, "letter in the search");
        rows[0] = pack("a");
        p.focus_widget(AVAILABLE);
        let toggle = keyboard(&mut p, &mut rows, &packs, KeyCode::Enter, PLAIN, &mut ev);
        assert_eq!(toggle, Some(PackKey::Toggle("a".into())));
        assert!(!p.keyboard, "Enter on a pack");
        keyboard(&mut p, &mut rows, &packs, KeyCode::ArrowDown, PLAIN, &mut ev);
        assert_eq!(rows[0], pack("b"));
        assert!(p.keyboard, "arrow inside the list");
    }

    /// Shift+Tab enters a list by its last row; an arrow past an end drops the choice and leaves.
    #[test]
    fn arrows_leave_a_list_by_its_ends() {
        let (mut p, mut rows, packs) = opened();
        let mut ev = Vec::new();
        let mut key = |p: &mut Panel, rows: &mut _, k, mods| keyboard(p, rows, &packs, k, mods, &mut ev);
        p.focus_widget(OPEN_FOLDER);
        key(&mut p, &mut rows, KeyCode::Tab, SHIFT);
        assert_eq!((focused(&p), &rows), (SELECTED, &[None, pack("c")]));
        key(&mut p, &mut rows, KeyCode::ArrowDown, PLAIN);
        assert_eq!((focused(&p), &rows), (DONE, &[None, None]));
        // Back up from below: last row again, then the title, then the search field.
        key(&mut p, &mut rows, KeyCode::ArrowUp, PLAIN);
        assert_eq!((focused(&p), &rows), (SELECTED, &[None, pack("c")]));
        key(&mut p, &mut rows, KeyCode::ArrowUp, PLAIN);
        assert_eq!((focused(&p), &rows), (SELECTED, &[None, Some(Row::Title)]));
        key(&mut p, &mut rows, KeyCode::ArrowUp, PLAIN);
        assert_eq!((focused(&p), &rows), (SEARCH, &[None, None]));
        // Down from the search: the list on the left; right: the other one.
        key(&mut p, &mut rows, KeyCode::ArrowDown, PLAIN);
        assert_eq!((focused(&p), &rows), (AVAILABLE, &[Some(Row::Title), None]));
        key(&mut p, &mut rows, KeyCode::ArrowRight, PLAIN);
        assert_eq!((focused(&p), &rows), (SELECTED, &[None, Some(Row::Title)]));
    }

    /// A pack clicked, then Tab up to "Done" and Enter: the pack used to be switched instead.
    #[test]
    fn enter_on_done_presses_the_button_after_a_pack_was_clicked() {
        let (mut p, mut rows, packs) = opened();
        rows[0] = pack("b");
        p.focus_widget(AVAILABLE);
        let mut ev = Vec::new();
        for _ in 0..3 {
            assert_eq!(keyboard(&mut p, &mut rows, &packs, KeyCode::Tab, PLAIN, &mut ev), None);
        }
        assert_eq!((focused(&p), &rows[0]), (DONE, &pack("b")));
        assert_eq!(keyboard(&mut p, &mut rows, &packs, KeyCode::Enter, PLAIN, &mut ev), None);
        assert_eq!(ev, [Event::Press(DONE)]);
    }
}
