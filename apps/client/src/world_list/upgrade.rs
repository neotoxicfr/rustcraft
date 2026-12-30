//! "Upgrade and play": what is seen while the files of an old world are moved
//! (`rc_sim::world_upgrade`), and what is said once it is over, whatever the outcome.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use rc_sim::lock::SessionLock;
use rc_sim::world_upgrade::{Count, Progress, UpgradeError, Work};
use rc_text::{Arg, Component};

use super::{BUGS_URL, ConfirmAction, In, Scr, Stage, alert, alert_with, background, confirm, feed, spawn, t};
use crate::gui::Gui;
use crate::options::Options;
use crate::server_list::Column;
use crate::widgets::{self, Event, Panel, Widget, chars, tr};

/// What moves the files of a world, given its lock (`rc_sim::world_upgrade::upgrade_to_play`).
pub(super) type Upgrade = fn(&Path, SessionLock, &Progress) -> Outcome;
/// The lock of the upgraded world, or why it was not upgraded.
pub(super) type Outcome = Result<SessionLock, UpgradeError>;

const CANCEL: u32 = 1;
const GRAY: u32 = 0xffa0_a0a0;
const BAR_WIDTH: i32 = 200;

/// The upgrade of a world going on in the background. Escape does nothing, like in the game.
pub(crate) struct Upgrading {
    pub panel: Panel,
    size: (i32, i32),
    dir: PathBuf,
    progress: Arc<Progress>,
    thread: Option<JoinHandle<Outcome>>,
}

impl Upgrading {
    /// An error: no thread to do it on, nothing was touched.
    pub(super) fn start(dir: PathBuf, lock: SessionLock, upgrade: Upgrade) -> Result<Upgrading, UpgradeError> {
        let progress = Arc::new(Progress::default());
        let (d, p) = (dir.clone(), progress.clone());
        let thread = spawn("world-upgrade", move || upgrade(&d, lock, &p))
            .map_err(|source| rc_sim::Error::Io { path: dir.clone(), source })?;
        Ok(Upgrading { panel: Panel::default(), size: (-1, -1), dir, progress, thread: Some(thread) })
    }

    /// The outcome once the work is over, given once, with the world it is about.
    pub(super) fn finished(&mut self) -> Option<(PathBuf, Outcome)> {
        let thread = self.thread.take_if(|thread| thread.is_finished())?;
        let stopped = |_| Err(UpgradeError::Unexpected("the upgrade stopped".into()));
        Some((self.dir.clone(), thread.join().unwrap_or_else(stopped)))
    }

    #[cfg(test)]
    pub(super) fn working(&self) -> bool {
        self.thread.as_ref().is_some_and(|thread| !thread.is_finished())
    }

    pub(super) fn layout(&mut self, gui: &Gui) {
        let size = (gui.width as i32, gui.height as i32);
        if self.size == size {
            return;
        }
        self.size = size;
        self.panel = cancel_button(size, &t(gui, "gui.cancel"), self.panel.keyboard);
    }

    pub(super) fn input(&mut self, gui: &Gui, i: &In<'_>) {
        self.layout(gui);
        let (events, _) = feed(&mut self.panel, i);
        self.answer(&events);
    }

    /// Cancel: asked for once; the screen stays until the upgrade says that it has stopped.
    pub(super) fn answer(&mut self, events: &[Event]) {
        if events.contains(&Event::Press(CANCEL)) {
            self.progress.cancel();
            if let Some(button) = self.panel.get_mut(CANCEL) {
                button.active = false;
            }
        }
    }

    pub(super) fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>, time: f64) {
        self.layout(gui);
        background(gui, o);
        let (cx, top) = (gui.width as i32 / 2, gui.height as i32 / 2 - 50);
        widgets::centered(gui, q, &chars(&t(gui, "upgradeWorld.title")), cx, top, 0xffff_ffff);
        for (y, shown) in Counts::of(&self.progress).shown(&gui.lang) {
            match shown {
                Shown::Text(text) => widgets::centered(gui, q, &chars(&text), cx, top + y, GRAY),
                Shown::Bar(filled) => {
                    let (left, y) = ((cx - BAR_WIDTH / 2) as f32, (top + y) as f32);
                    gui.fill(left, y, left + BAR_WIDTH as f32, y + 2.0, 0xff00_0000);
                    gui.fill(left, y, left + filled as f32, y + 2.0, 0xff00_ff00);
                }
            }
        }
        self.panel.draw(gui, q, mouse, time);
    }
}

/// Screen left by another way than its end (window closed): the upgrade is cancelled and waited for,
/// rather than killed while files are changing place.
impl Drop for Upgrading {
    fn drop(&mut self) {
        self.progress.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The only button of the screen.
pub(super) fn cancel_button((w, h): (i32, i32), label: &str, keyboard: bool) -> Panel {
    let mut panel = Panel::new(vec![Widget::button(CANCEL, (w - 200) / 2, h / 2 + 100, 200, label)]);
    panel.keyboard = keyboard;
    panel
}

/// A line of the progress, centred.
#[derive(Debug, PartialEq)]
pub(super) enum Shown {
    Text(String),
    /// Bar filled over so many of its 200 units.
    Bar(i32),
}

/// Where an upgrade is: what is done, out of how much.
pub(super) struct Counts {
    pub stages: (u32, u32),
    pub operations: (u32, u32),
    pub work_operations: (u32, u32),
    pub work: Work,
}

impl Counts {
    fn of(progress: &Progress) -> Counts {
        let read = |count: &Count| (count.done(), count.total());
        Counts {
            stages: read(&progress.stages),
            operations: read(&progress.operations),
            work_operations: read(&progress.work_operations),
            work: progress.work(),
        }
    }

    /// The lines under the title, each with its distance to the top of the title: the file rules
    /// begun and the operations done, then what is being worked on and how far that is.
    pub(super) fn shown(&self, lang: &rc_text::Lang) -> Vec<(i32, Shown)> {
        let text = |key: &str, args: &[u32]| {
            Shown::Text(tr(lang, key, &args.iter().map(u32::to_string).collect::<Vec<_>>()))
        };
        let share = |(done, total): (u32, u32)| match total {
            0 => 0.0,
            total => (done as f32 / total as f32).clamp(0.0, 1.0),
        };
        let bar = |share: f32| Shown::Bar((share * BAR_WIDTH as f32).round() as i32);
        let (done, total) = self.operations;
        if total == 0 {
            return vec![(12, text("upgradeWorld.info.scanning", &[]))];
        }
        let kind = match self.work {
            Work::Files => "upgradeWorld.progress.type.files",
            Work::LegacyStructures => "upgradeWorld.progress.type.legacy_structures",
        };
        let work = share(self.work_operations);
        vec![
            (12, bar(share(self.stages))),
            (19, text("upgradeWorld.info.converted", &[done])),
            (31, text("upgradeWorld.info.total", &[total])),
            (43, text("upgradeWorld.info.file_fix_stage", &[self.stages.0, self.stages.1])),
            (77, text(kind, &[])),
            (89, bar(work)),
            (96, text("upgradeWorld.progress.percentage", &[(work * 100.0).floor() as u32])),
        ]
    }
}

/// What is said once an upgrade is over: "join now?", or why the world was not upgraded.
pub(super) fn after(lang: &rc_text::Lang, dir: &Path, outcome: Result<(), UpgradeError>) -> Scr {
    let error = match outcome {
        Ok(()) => {
            return confirm(
                lang,
                Component::translate("upgradeWorld.done", vec![]),
                Component::translate("upgradeWorld.joinNow", vec![]),
                ("gui.yes", ConfirmAction::Open(dir.to_owned(), Stage::Experimental)),
                ("gui.no", ConfirmAction::ToList),
            );
        }
        Err(error) => error,
    };
    if !matches!(error, UpgradeError::Canceled) {
        eprintln!("upgrade of {}: {error}", dir.display());
    }
    let said = |key: &str| Component::translate(key, vec![]);
    let told = |title: &str, message: Component| alert(lang, title, message, ConfirmAction::ToList);
    match error {
        UpgradeError::Canceled => alert_with(
            lang,
            said("upgradeWorld.canceled.title"),
            said("upgradeWorld.canceled.message"),
            ("gui.ok", ConfirmAction::ToList),
        ),
        UpgradeError::Link(_) => told("upgradeWorld.symlink.title", said("upgradeWorld.symlink.message")),
        UpgradeError::TargetExists(_) => aborted(lang, "upgradeWorld.aborted.file_already_exists"),
        // The game stops on a crash report for the second one; its world is not harmed either.
        UpgradeError::Aborted(_) | UpgradeError::Unexpected(_) => aborted(lang, "upgradeWorld.aborted.message"),
        UpgradeError::FailedCleanup { new_world, .. } => left_beside(lang, new_world),
        UpgradeError::Unsupported(_) => told(
            "upgradeWorld.aborted.title",
            Component::text(format!(
                "A world from before 1.13 needs data of the installed game {}, which could not be read.\n\
                 The world remains as it was before.",
                rc_data::game::VERSION
            )),
        ),
    }
}

/// The world was upgraded, but it is in the folder `new_world`, beside what is left of the old one.
pub(super) fn left_beside(lang: &rc_text::Lang, new_world: String) -> Scr {
    let mut name = Component::text(new_world);
    name.style.color = Some(0x80_8080);
    let message = Component::translate("upgradeWorld.failed_cleanup.message", vec![Arg::Component(name)]);
    alert(lang, "upgradeWorld.failed_cleanup.title", message, ConfirmAction::ToList)
}

const BACK: u32 = 1;
const REPORT: u32 = 2;

/// "Failed to upgrade the world", with a way to report it.
fn aborted(lang: &rc_text::Lang, message: &str) -> Scr {
    let button = |id: u32, key: &str| (id, tr(lang, key, &[]), 150);
    let column = Column::question(
        Component::translate("upgradeWorld.aborted.title", vec![]),
        Component::translate(message, vec![]),
        vec![button(BACK, "gui.back"), button(REPORT, "upgradeWorld.aborted.reportBug")],
    );
    // Escape: the last answer.
    Scr::Ask(Box::new(column), vec![(REPORT, ConfirmAction::AskLink(BUGS_URL)), (BACK, ConfirmAction::ToList)])
}
