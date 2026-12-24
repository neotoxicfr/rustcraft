//! "Edit World" (`docs/specs/world-screens.md` § 3): rename, reset the icon,
//! open the folder, zip backup into `backups`, backups folder, optimization
//! (backup offered, then rewriting of the chunks with progress).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rc_text::StyledChar;

use crate::gui::Gui;
use crate::options::Options;
use crate::widgets::{self, Event, Kind, Panel, TextField, Widget, chars, tr};
use crate::world_list::{After, BackupConfirm, In, Job, Msg, Scr, Summary, background, colored, feed, t};

const NAME: u32 = 1;
const RESET_ICON: u32 = 2;
const FOLDER: u32 = 3;
const BACKUP: u32 = 4;
const BACKUP_FOLDER: u32 = 5;
const OPTIMIZE: u32 = 6;
const SAVE: u32 = 7;
const CANCEL: u32 = 8;

pub struct EditWorld {
    pub panel: Panel,
    size: (i32, i32),
    dir: PathBuf,
    /// Folder of the backups, created when its button opens it.
    backups: PathBuf,
    name: String,
    /// World lock held during editing (released when the screen closes).
    _lock: rc_sim::lock::SessionLock,
    top: i32,
    /// Title and name label, kept for one language table.
    title: Kept<u64>,
    label: Kept<u64>,
}

/// Styled text kept between frames while its key (language table, shown values) stays the same.
struct Kept<K> {
    key: Option<K>,
    chars: Vec<StyledChar>,
}

impl<K> Default for Kept<K> {
    fn default() -> Self {
        Kept { key: None, chars: Vec::new() }
    }
}

impl<K: PartialEq> Kept<K> {
    fn get(&mut self, key: K, make: impl FnOnce() -> Vec<StyledChar>) -> &[StyledChar] {
        if self.key.as_ref() != Some(&key) {
            self.chars = make();
            self.key = Some(key);
        }
        &self.chars
    }
}

impl EditWorld {
    /// World locked for editing (refused if it is open elsewhere).
    pub fn new(s: &Summary) -> Result<EditWorld, String> {
        let lock = rc_sim::lock::SessionLock::take(&s.dir).map_err(|e| e.to_string())?;
        let level = rc_sim::level::Level::read(&s.dir).map_err(|e| e.to_string())?;
        let name = if level.name.is_empty() { s.id.clone() } else { level.name };
        Ok(EditWorld {
            panel: Panel::default(),
            size: (-1, -1),
            dir: s.dir.clone(),
            backups: crate::servers::game_dir().join("backups"),
            name,
            _lock: lock,
            top: 0,
            title: Kept::default(),
            label: Kept::default(),
        })
    }

    fn value(&self) -> String {
        match self.panel.get(NAME).map(|w| &w.kind) {
            Some(Kind::Field(f)) => f.value(),
            _ => self.name.clone(),
        }
    }

    pub(crate) fn layout(&mut self, gui: &Gui) {
        let size = (gui.width as i32, gui.height as i32);
        if self.size == size {
            return;
        }
        let first = self.size.0 == -1;
        if !first {
            self.name = self.value();
        }
        self.size = size;
        let (w, h) = size;
        // Column of 200, spacing 5, centered: 20 + 9 + 20 + 5 × 20 + 20 + 20 and 9 gaps.
        let x = (w - 200) / 2;
        let top = (h - 234) / 2;
        self.top = top;
        let mut f = TextField::new(Vec::new());
        f.replace(self.name.chars().collect(), usize::MAX);
        let field = Widget::new(NAME, Kind::Field(Box::new(f)), x, top + 39, 200, 20, Vec::new())
            .named(t(gui, "selectWorld.enterName"));
        let mut reset = Widget::button(RESET_ICON, x, top + 64, 200, &t(gui, "selectWorld.edit.resetIcon"));
        reset.active = self.dir.join("icon.png").is_file();
        let mut save = Widget::button(SAVE, x, top + 214, 98, &t(gui, "selectWorld.edit.save"));
        save.active = !self.name.trim().is_empty();
        let focus = self.panel.focus;
        let keyboard = self.panel.keyboard;
        self.panel = Panel::new(vec![
            field,
            reset,
            Widget::button(FOLDER, x, top + 89, 200, &t(gui, "selectWorld.edit.openFolder")),
            Widget::button(BACKUP, x, top + 114, 200, &t(gui, "selectWorld.edit.backup")),
            Widget::button(BACKUP_FOLDER, x, top + 139, 200, &t(gui, "selectWorld.edit.backupFolder")),
            Widget::button(OPTIMIZE, x, top + 164, 200, &t(gui, "selectWorld.edit.optimize")),
            save,
            Widget::button(CANCEL, x + 102, top + 214, 98, &t(gui, "gui.cancel")),
        ]);
        self.panel.keyboard = keyboard;
        if first {
            self.panel.focus_widget(NAME);
        } else {
            self.panel.focus = focus;
        }
    }

    fn rename(&self) -> Vec<Msg> {
        let name = self.value();
        if let Err(e) = rc_sim::storage::rename(&self.dir, &name) {
            eprintln!("renaming {}: {e}", self.dir.display());
            let id = self.dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            return vec![
                Msg::Out(crate::world_list::Out::toast(
                    rc_text::Component::translate("selectWorld.access_failure", vec![]),
                    Some(rc_text::Component::text(id)),
                )),
                Msg::ToList,
            ];
        }
        vec![Msg::ToList]
    }

    pub(crate) fn input(&mut self, gui: &Gui, i: &In<'_>) -> Vec<Msg> {
        self.layout(gui);
        // Enter in the name field: save.
        if let In::Key(k @ (winit::keyboard::KeyCode::Enter | winit::keyboard::KeyCode::NumpadEnter), _) = i
            && self.panel.focus.and_then(|f| self.panel.widgets.get(f)).is_some_and(|w| w.id == NAME)
        {
            let _ = k;
            return self.rename();
        }
        let (ev, escape) = feed(&mut self.panel, i);
        let mut out = Vec::new();
        if escape {
            out.push(Msg::ToList);
        }
        for e in ev {
            match e {
                Event::Edit(NAME) => {
                    let blank = self.value().trim().is_empty();
                    if let Some(s) = self.panel.get_mut(SAVE) {
                        s.active = !blank;
                    }
                }
                Event::Press(RESET_ICON) => {
                    let _ = std::fs::remove_file(self.dir.join("icon.png"));
                    if let Some(b) = self.panel.get_mut(RESET_ICON) {
                        b.active = false;
                    }
                }
                Event::Press(FOLDER) => crate::links::open_dir(&self.dir),
                Event::Press(BACKUP) => out.push(Msg::Job(Job::Backup(self.dir.clone(), After::ToList))),
                Event::Press(BACKUP_FOLDER) => {
                    let _ = std::fs::create_dir_all(&self.backups);
                    crate::links::open_dir(&self.backups);
                }
                Event::Press(OPTIMIZE) => {
                    out.push(Msg::Push(Scr::Backup(Box::new(BackupConfirm::optimize(gui, &self.dir)))));
                }
                Event::Press(SAVE) => out.extend(self.rename()),
                Event::Press(CANCEL) => out.push(Msg::ToList),
                _ => {}
            }
        }
        out
    }

    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>, time: f64) {
        self.layout(gui);
        background(gui, o);
        let w = gui.width as i32;
        let lang = gui.lang.generation;
        let title = self.title.get(lang, || chars(&t(gui, "selectWorld.edit.title")));
        widgets::centered(gui, q, title, w / 2, 15, 0xffff_ffff);
        let label = self.label.get(lang, || colored(&t(gui, "selectWorld.enterName"), 0xaa_aaaa));
        gui.text(q, label, ((w - 200) / 2) as f32, (self.top + 25) as f32, 0xffff_ffff, true, 0);
        self.panel.draw(gui, q, mouse, time);
    }
}

// ---------- Optimization ----------

const O_CANCEL: u32 = 1;

pub struct Optimizing {
    pub panel: Panel,
    size: (i32, i32),
    title: String,
    progress: Arc<rc_sim::storage::Optimize>,
    thread: Option<std::thread::JoinHandle<()>>,
    texts: OptimizeTexts,
}

/// Texts of the optimisation screen, each rebuilt when its value or the language table changes.
#[derive(Default)]
struct OptimizeTexts {
    title: Kept<u64>,
    status: Kept<(u8, u8, u64)>,
    counts: [Kept<(u32, u64)>; 3],
    counter: Kept<(u32, u32, u64)>,
    percent: Kept<(i32, u64)>,
}

/// Status line of the optimisation: counting before any pass works, then "upgrading" or
/// "finishing up" for the pass (entities, points of interest, chunks). A pass still counting
/// keeps the previous status with its own name, as in the game. A chunk whose conversion failed
/// ends it all, whatever the pass.
fn optimize_status(stage: u8, pass: u8) -> String {
    let kind = usize::from(pass).checked_sub(1).and_then(|i| rc_sim::storage::OPTIMIZE_PASSES.get(i));
    match (stage, kind) {
        (3, _) => "optimizeWorld.stage.failed".to_owned(),
        (0, _) | (_, None) => "optimizeWorld.stage.counting".to_owned(),
        (1, Some((_, k))) => format!("optimizeWorld.stage.upgrading.{k}"),
        (_, Some((_, k))) => format!("optimizeWorld.stage.finished.{k}"),
    }
}

/// Colour of a dimension's part of the bar; those of data packs share one.
fn dimension_color(name: &str) -> u32 {
    match name {
        "minecraft:overworld" => 0xff33_6622,
        "minecraft:the_nether" => 0xff66_4433,
        "minecraft:the_end" => 0xff77_8855,
        _ => 0xffdd_dddd,
    }
}

impl Optimizing {
    /// The world's `level.dat` brought up to date, then its chunks optimised in the background. An
    /// error: nothing was touched, the world is not optimised.
    pub fn new(dir: &Path, erase: bool) -> Result<Optimizing, rc_sim::Error> {
        let data = crate::create_world::shared_data();
        let rules = rc_sim::packs::OpenRules { links: Some(crate::servers::allowed_symlinks()), safe_mode: false };
        let (name, progress) = rc_sim::storage::refresh_level(dir, data.as_deref(), rules)?;
        let progress = Arc::new(progress);
        let p = progress.clone();
        let d = dir.to_owned();
        let thread = std::thread::Builder::new()
            .name("world-optimization".into())
            .spawn(move || rc_sim::storage::optimize(&d, erase, &p))
            .ok();
        let (panel, texts) = (Panel::default(), Default::default());
        Ok(Optimizing { panel, size: (-1, -1), title: name, progress, thread, texts })
    }

    /// End of the work: back to the list. A worker that could not be started ends it at once,
    /// instead of showing a progress that never moves.
    pub(crate) fn tick(&mut self) -> Vec<Msg> {
        if self.thread.as_ref().is_none_or(std::thread::JoinHandle::is_finished) {
            self.join();
            return vec![Msg::ToList];
        }
        Vec::new()
    }

    fn join(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    /// Cancel: the list comes back once the worker has really stopped, as the world is free again
    /// from there. The screen stays until then (a moment: the worker gives up its region files)
    /// instead of freezing the window.
    fn cancel(&mut self) -> Vec<Msg> {
        self.progress.cancel.store(true, Ordering::Release);
        if !rc_sim::storage::optimize_cancels_at_once() {
            self.join();
        }
        self.tick()
    }

    pub(crate) fn shown_title(&self, lang: &rc_text::Lang) -> String {
        tr(lang, "optimizeWorld.title", std::slice::from_ref(&self.title))
    }

    pub(crate) fn layout(&mut self, gui: &Gui) {
        let size = (gui.width as i32, gui.height as i32);
        if self.size == size {
            return;
        }
        self.size = size;
        let (w, h) = size;
        self.panel = Panel::new(vec![Widget::button(O_CANCEL, w / 2 - 100, h / 4 + 150, 200, &t(gui, "gui.cancel"))]);
    }

    pub(crate) fn input(&mut self, gui: &Gui, i: &In<'_>) -> Vec<Msg> {
        self.layout(gui);
        let (ev, _) = feed(&mut self.panel, i);
        if ev.contains(&Event::Press(O_CANCEL)) {
            return self.cancel();
        }
        Vec::new()
    }

    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>, time: f64) {
        self.layout(gui);
        background(gui, o);
        let (w, h) = (gui.width as i32, gui.height as i32);
        let p = &self.progress;
        let lang = gui.lang.generation;
        let name = &self.title;
        let texts = &mut self.texts;
        let title = texts.title.get(lang, || chars(&tr(&gui.lang, "optimizeWorld.title", std::slice::from_ref(name))));
        widgets::centered(gui, q, title, w / 2, 20, 0xffff_ffff);
        let (x0, x1) = (w / 2 - 150, w / 2 + 150);
        let y0 = h / 4 + 100;
        let y1 = y0 + 10;
        const GRAY: u32 = 0xffa0_a0a0;
        let (stage, pass) = (p.stage.load(Ordering::Acquire), p.pass.load(Ordering::Acquire));
        let status = texts.status.get((stage, pass, lang), || chars(&t(gui, &optimize_status(stage, pass))));
        widgets::centered(gui, q, status, w / 2, y0 - 9 - 2, GRAY);
        let total = p.total.load(Ordering::Relaxed);
        if total > 0 {
            let f = |v: i32| v as f32;
            gui.fill(f(x0 - 1), f(y0 - 1), f(x1 + 1), f(y1 + 1), 0xff00_0000);
            let (conv, skip) = (p.converted.load(Ordering::Relaxed), p.skipped.load(Ordering::Relaxed));
            let lines = [
                ("optimizeWorld.info.converted", conv, 40),
                ("optimizeWorld.info.skipped", skip, 40 + 12),
                ("optimizeWorld.info.total", total, 40 + 24),
            ];
            for (kept, (key, v, y)) in texts.counts.iter_mut().zip(lines) {
                let s = kept.get((v, lang), || chars(&tr(&gui.lang, key, &[v.to_string()])));
                gui.text(q, s, x0 as f32, y as f32, GRAY, true, 0);
            }
            // Bar: one part per dimension, each as long as its share of the pass's region files.
            let mut x = 0;
            for (k, name) in p.dims.iter().enumerate() {
                let len = (p.dim_progress(k) * (x1 - x0) as f32).floor() as i32;
                gui.fill(f(x0 + x), f(y0), f(x0 + x + len), f(y1), dimension_color(name));
                x += len;
            }
            let done = conv + skip;
            let counter = texts.counter.get((done, total, lang), || {
                chars(&tr(&gui.lang, "optimizeWorld.progress.counter", &[done.to_string(), total.to_string()]))
            });
            widgets::centered(gui, q, counter, w / 2, y0 + 2 * 9 + 2, GRAY);
            let pct = (p.progress() * 100.0).floor() as i32;
            let percent = texts.percent.get((pct, lang), || {
                chars(&tr(&gui.lang, "optimizeWorld.progress.percentage", &[pct.to_string()]))
            });
            widgets::centered(gui, q, percent, w / 2, y0 + (y1 - y0) / 2 - 9 / 2, GRAY);
        }
        self.panel.draw(gui, q, mouse, time);
    }
}

/// Screen left by another way than its end or Cancel (window closed): the work is cancelled and
/// waited for, like the game, rather than killed halfway through writing a region file.
impl Drop for Optimizing {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Release);
        self.join();
    }
}

#[cfg(test)]
#[path = "tests_ecarts_fl_m7.rs"]
mod tests_ecarts_fl_m7;

#[cfg(test)]
#[path = "tests_ecarts_m24_optimize.rs"]
mod tests_ecarts_m24_optimize;

#[cfg(test)]
mod tests {
    use super::*;

    /// No worker (its thread could not be started): the next tick goes back to the list instead
    /// of leaving a screen that only Cancel can close.
    #[test]
    fn optimizing_without_a_worker_returns_to_the_list() {
        let mut o = Optimizing {
            panel: Panel::default(),
            size: (-1, -1),
            title: String::new(),
            progress: Arc::default(),
            thread: None,
            texts: OptimizeTexts::default(),
        };
        assert!(matches!(o.tick()[..], [Msg::ToList]));
    }

    /// "Open World Folder" and "Open Backups Folder" clicked: each opens its folder, the backups one
    /// created if missing. Without an installed game or a GPU: skipped (`RUSTCRAFT_OPT_REQUIRE=1`:
    /// failure).
    #[test]
    fn folder_buttons_open_their_folder() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        gui.begin(tests_opt::W, tests_opt::H);
        let root = rc_testdata::scratch(std::env::temp_dir().join("rc-edit-world-folders"));
        let (dir, backups) = (root.join("world"), root.join("backups"));
        std::fs::create_dir_all(&dir).expect("world folder");
        let mut s = EditWorld {
            panel: Panel::default(),
            size: (-1, -1),
            dir: dir.clone(),
            backups: backups.clone(),
            name: "world".into(),
            _lock: rc_sim::lock::SessionLock::take(&dir).expect("lock"),
            top: 0,
            title: Kept::default(),
            label: Kept::default(),
        };
        s.layout(&gui);
        for (button, folder) in [(FOLDER, dir), (BACKUP_FOLDER, backups)] {
            let w = s.panel.get(button).expect("button");
            let middle = ((w.x + w.w / 2) as f32, (w.y + w.h / 2) as f32);
            s.input(&gui, &In::Press(middle, 0, false));
            s.input(&gui, &In::Release);
            assert_eq!(crate::links::tests::take_opened(), [folder.to_string_lossy()]);
            assert!(folder.is_dir());
        }
    }

    /// A kept text is made again only when its key changes.
    #[test]
    fn kept_text_is_rebuilt_on_a_new_key_only() {
        let mut kept = Kept::default();
        let mut made = 0;
        for key in [1, 1, 2, 2, 1] {
            let s = kept.get(key, || {
                made += 1;
                crate::gui::plain(&key.to_string())
            });
            assert_eq!(s.len(), 1);
        }
        assert_eq!(made, 3);
    }

    /// Status per pass, with the names of the game (chunks for the block pass).
    #[test]
    fn optimize_status_names_the_pass() {
        assert_eq!(optimize_status(0, 0), "optimizeWorld.stage.counting");
        assert_eq!(optimize_status(0, 1), "optimizeWorld.stage.counting");
        assert_eq!(optimize_status(1, 1), "optimizeWorld.stage.upgrading.entities");
        assert_eq!(optimize_status(2, 1), "optimizeWorld.stage.finished.entities");
        // Next pass counting after a finished one: its name, still "finishing up".
        assert_eq!(optimize_status(2, 2), "optimizeWorld.stage.finished.poi");
        assert_eq!(optimize_status(1, 3), "optimizeWorld.stage.upgrading.chunks");
        assert_eq!(optimize_status(2, 3), "optimizeWorld.stage.finished.chunks");
        assert_eq!(optimize_status(3, 3), "optimizeWorld.stage.failed");
    }
}
