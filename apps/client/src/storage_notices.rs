//! What the storage of the singleplayer world reports, shown over any screen like the game: a
//! notification for a chunk that could not be read or written, its details in a file of the
//! `debug` folder, and another for a disk nearly full.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_sim::storage_alerts::{ChunkFailure, StorageAlerts};
use rc_text::{Arg, Component};

use crate::crash_report::{self, Crash, Kind};
use crate::gui::Gui;
use crate::toasts::{ToastId, Toasts};

/// Free space under which a report is not written.
const ROOM_FOR_A_REPORT: u64 = 8192;

#[derive(Default)]
pub struct StorageNotices {
    /// Alerts of the last world opened, followed until the next one: its closing save, done once
    /// the world is left, may fail too.
    pub world: Option<Arc<StorageAlerts>>,
}

impl StorageNotices {
    /// The alerts come since the last call turned into notifications, and the reports written.
    pub fn show(&self, toasts: &mut Toasts, gui: &Gui) {
        let Some(alerts) = &self.world else { return };
        let failures = alerts.take_failures();
        for f in &failures {
            let (id, title) = notice(f);
            let message = Component::translate("chunk.toast.checkLog", vec![]);
            toasts.system_keyed(gui, Some(id), &title, Some(&message), 5000.0);
        }
        if alerts.take_low_disk() {
            let title = Component::translate("chunk.toast.lowDiskSpace", vec![]);
            let message = Component::translate("chunk.toast.lowDiskSpace.description", vec![]);
            toasts.system_keyed(gui, Some(("low_disk_space", 0)), &title, Some(&message), 10_000.0);
        }
        if failures.is_empty() {
            return;
        }
        // Off the display thread: the disk is the very thing that just failed.
        let write_all = move || {
            let dir = crate::servers::game_dir().join("debug");
            for f in &failures {
                match write_report(&dir, f) {
                    Ok(path) => eprintln!("chunk failure: details in {}", path.display()),
                    Err(e) => eprintln!("chunk failure: details not written: {e}"),
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("chunk-failure-report".into()).spawn(write_all) {
            eprintln!("chunk failure: details not written: {e}");
        }
    }
}

/// Notification of a failure: its id (one for the reads, one for the writes: a new failure takes
/// the place of the one shown) and its title, in red, with the chunk's position.
fn notice(f: &ChunkFailure) -> (ToastId, Component) {
    let (id, key) = if f.load {
        ("chunk_load_failure", "chunk.toast.loadFailure")
    } else {
        ("chunk_save_failure", "chunk.toast.saveFailure")
    };
    let mut title = Component::translate(key, vec![Arg::Text(position(f))]);
    title.style.color = Some(0xFF5555);
    ((id, 0), title)
}

fn position(f: &ChunkFailure) -> String {
    format!("[{}, {}]", f.chunk.0, f.chunk.1)
}

/// The report of a failure written into `dir` (created if missing): the crash report's layout with
/// its own title, and a section on the chunk. Two failures of the same second share a file, the
/// last one stays (quirk of the game).
fn write_report(dir: &Path, f: &ChunkFailure) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    if rc_sim::storage::usable_space(dir) < ROOM_FOR_A_REPORT {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    let level = rc_sim::storage::sanitize_name(&f.level);
    let path = dir.join(format!("chunk-{level}-{}-server.txt", crate::debug_keys::file_stamp()));
    let text = report(f, &crash_report::system(), &crash_report::now_text(), crash_report::nanos());
    std::fs::write(&path, text)?;
    Ok(path)
}

fn report(f: &ChunkFailure, system: &[(String, String)], time: &str, nanos: u128) -> String {
    let title = if f.load { "Chunk load failure" } else { "Chunk save failure" };
    let crash = Crash { title, error: &f.error, thread: "", at: &[] };
    let text = crash_report::format(&crash, system, time, nanos);
    let body = text.strip_prefix(&crash_report::header(Kind::Crash, nanos)).unwrap_or(&text);
    let chunk = format!(
        "-- Chunk Info --\nDetails:\n\tLevel: {}\n\tDimension: {}\n\tStorage: {}\n\tPosition: {}\n\n",
        f.level,
        f.dimension,
        f.storage,
        position(f)
    );
    const SYSTEM: &str = "-- System Details --";
    crash_report::header(Kind::ChunkIo, nanos) + &body.replacen(SYSTEM, &(chunk + SYSTEM), 1)
}

#[cfg(test)]
#[path = "tests_ecarts_m24.rs"]
mod tests_ecarts_m24;
