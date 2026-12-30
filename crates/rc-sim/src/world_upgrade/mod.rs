//! Upgrade of a world folder whose files are laid out the old way ("upgrade and play"): worlds
//! whose `level.dat` was written before data version 4899. Everything else is converted when it is
//! read (`rc-datafix`); here, files change place and `level.dat` is cut into several files.
//!
//! The new world is prepared apart, in `<world>/filefix`, without touching one old file
//! (`tree.rs`), then takes the old one's place by renames (`swap.rs`). An upgrade cut by a crash or
//! a power loss starts again at the next opening, or is finished when files had begun to move
//! (`resume.rs`). Folder and file names on the disk are the game's.
//!
//! # For the opening of a world and its screens
//!
//! [`upgrade`] is given the world's lock and gives back the one of the upgraded world, whose
//! `level.dat` is then to be read again. It does nothing to a world that needs no upgrade. On an
//! error the lock is released, and [`UpgradeError`] says which message the game shows. The caller
//! asks for a backup first. The screen reads [`Progress`] from another thread, and cancels there.
//! Without a screen ([`unattended`]), nothing is asked and the percentage in the log is all there is.
//!
//! An exchange cut once the new world is complete leaves it beside the old folder, which may have
//! lost its files: that folder is not upgraded again, and no new world is to be created in its
//! place ([`cut_upgrade_of`]). The game does both, and the player finds an empty world.
//!
//! # For the file rules
//!
//! `RULES` lists the game's eight file rules; the module of a rule gives its operations:
//!
//! ```text
//! pub(super) const PLAYER_FOLDERS: &[Operation] = &[
//!     Operation::Move("advancements", "players/advancements"),
//!     ...
//! ];
//! ```
//!
//! One `Operation` is one step of the progress bar, and cancelling is looked at before each, as in
//! the game. A rule that opens files is an `Operation::Run(fn)`, given the `Upgrade`:
//!
//! - `upgrade.tree` (a `Tree`): `exists`, `names`, `folders`, `rename` (the game's move: the
//!   upgrade stops when the target is taken), `rename_matching`, `delete` (a folder only when
//!   empty), `read`, `write`, `edit_region`. Paths are relative to the world, with `/`.
//! - `read_level`, `read_saved_data`: content converted to the rule's version, `None` when the file
//!   is missing. As in the game, converting leaves the `DataVersion` found in the data: `Data` still
//!   says which version the world comes from. `write_level`, `write_saved_data`, `write_player` set
//!   it to the rule's version, and return nothing: as in the game, a file that cannot be written is
//!   reported and the upgrade goes on, without what the file was to hold.
//! - `convert`: a compound taken out of `level.dat` (the player, the generation settings).
//! - `upgrade.progress`: `set_work`, `add_total`, `finish` and `check_canceled`, for a rule that
//!   counts chunks. `converted` turns the outcome of a chunk's conversion into an error.

mod hardcore;
mod level_split;
mod moves;
mod resume;
mod structures;
mod swap;
mod tree;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rc_datafix::{CURRENT_VERSION, FileKind, Outcome, SavedData};
use rc_proto::Reader;
use rc_proto::nbt::{self, Nbt};

use self::resume::Move;
use self::swap::Carry;
use self::tree::Tree;
use crate::Error;
use crate::lock::SessionLock;
use crate::nbtio::{self, set, take};

/// Working folder of an upgrade, in the world.
const WORK_FOLDER: &str = "filefix";
/// The prepared world, in the working folder.
const NEW_WORLD: &str = "new_world";
/// The files still to move, in the working folder: there only while files are moving.
const MOVE_LIST: &str = "upgrade_in_progress.json";

/// Largest `level.dat` the end of the upgrade accepts, counted by [`accounted_size`].
const MAX_LEVEL_SIZE: usize = 2_097_152;

/// The game's file rules, in the order they run.
const RULES: &[FileRule] = &[
    FileRule { version: 1493, operations: structures::STRUCTURE_INDEX },
    FileRule { version: 4772, operations: moves::RESOURCE_PACK },
    FileRule { version: 4772, operations: moves::DIMENSIONS },
    FileRule { version: 4772, operations: moves::PLAYERS },
    FileRule { version: 4772, operations: level_split::LEVEL_SETTINGS },
    FileRule { version: 4772, operations: moves::OBSOLETE_FILES },
    FileRule { version: 4773, operations: moves::SAVED_STRUCTURES },
    FileRule { version: 4899, operations: hardcore::SPECTATORS },
];

/// A change of the world's files made by one version of the game.
struct FileRule {
    version: i32,
    operations: &'static [Operation],
}

enum Operation {
    /// Moves a file or a folder ([`Tree::rename`]).
    Move(&'static str, &'static str),
    /// Deletes a file or an empty folder ([`Tree::delete`]).
    Delete(&'static str),
    Run(fn(&mut Upgrade<'_>) -> Result<(), UpgradeError>),
}

/// Why a world was not upgraded, by what the game shows. Unless said otherwise, the world is as it
/// was.
#[derive(Debug, thiserror::Error)]
pub enum UpgradeError {
    /// `upgradeWorld.canceled`.
    #[error("world upgrade canceled")]
    Canceled,
    /// `upgradeWorld.symlink`: something in the world is neither a file nor a folder.
    #[error("{0} is a link")]
    Link(PathBuf),
    /// `upgradeWorld.aborted` with the text `file_already_exists`.
    #[error("{0} already exists")]
    TargetExists(String),
    /// `upgradeWorld.aborted` with the text `message`. When files that had begun to move could not
    /// all be moved back, the next opening goes on with the upgrade.
    #[error("world upgrade aborted: {0}")]
    Aborted(#[from] Error),
    /// `upgradeWorld.failed_cleanup`: the upgrade succeeded, but the new world is under this folder
    /// name, beside what is left of the old one.
    #[error("world upgraded in the folder {new_world}, the old one could not be replaced: {cause}")]
    FailedCleanup { new_world: String, cause: Error },
    /// The game's crash report "Failed to update file structure".
    #[error("failed to update file structure: {0}")]
    Unexpected(String),
    /// Not in the game: what the conversion of data from before 1.13 reads in the installed game is
    /// not to be had.
    #[error("{0}: open the world first with the official game {game}", game = rc_data::game::VERSION)]
    Unsupported(String),
}

/// What the operations done so far apply to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// `upgradeWorld.progress.type.files`.
    Files,
    /// `upgradeWorld.progress.type.legacy_structures`.
    LegacyStructures,
}

/// Steps done, out of how many.
#[derive(Debug, Default)]
pub struct Count {
    done: AtomicU32,
    total: AtomicU32,
}

impl Count {
    pub fn done(&self) -> u32 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> u32 {
        self.total.load(Ordering::Relaxed)
    }

    fn reset(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
    }
}

/// What the progress screen shows. Nothing is counted while an interrupted upgrade is finished.
#[derive(Debug, Default)]
pub struct Progress {
    canceled: AtomicBool,
    legacy_structures: AtomicBool,
    /// Every operation; the total is 0 until they are counted.
    pub operations: Count,
    /// Operations since the last change of [`Progress::work`].
    pub work_operations: Count,
    /// File rules begun, out of those the world needs.
    pub stages: Count,
    /// When the percentage was last written to the log.
    logged: Mutex<Option<Instant>>,
}

impl Progress {
    /// Asks for the upgrade to stop; without effect once the last operation is done.
    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::Relaxed);
    }

    pub fn work(&self) -> Work {
        if self.legacy_structures.load(Ordering::Relaxed) { Work::LegacyStructures } else { Work::Files }
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::Relaxed)
    }

    fn check_canceled(&self) -> Result<(), UpgradeError> {
        if self.is_canceled() { Err(UpgradeError::Canceled) } else { Ok(()) }
    }

    fn set_work(&self, work: Work) {
        self.legacy_structures.store(work == Work::LegacyStructures, Ordering::Relaxed);
        self.work_operations.reset();
    }

    fn add_total(&self, operations: u32) {
        self.operations.total.fetch_add(operations, Ordering::Relaxed);
        self.work_operations.total.fetch_add(operations, Ordering::Relaxed);
    }

    fn finish(&self, operations: u32) {
        self.operations.done.fetch_add(operations, Ordering::Relaxed);
        self.work_operations.done.fetch_add(operations, Ordering::Relaxed);
        if let Some(percent) = self.percent_to_log(Instant::now()) {
            eprintln!("Upgrading progress: {percent}%");
        }
    }

    /// The percentage done, at most once a second.
    fn percent_to_log(&self, now: Instant) -> Option<u32> {
        let mut logged = self.logged.lock().unwrap_or_else(PoisonError::into_inner);
        if logged.is_some_and(|last| now.duration_since(last) < Duration::from_secs(1)) {
            return None;
        }
        *logged = Some(now);
        Some((self.operations.done() as f32 / self.operations.total() as f32 * 100.0) as u32)
    }
}

/// Upgrades the files of `world` if its `level.dat` is old enough to need it, and brings
/// `level.dat` to the current version. See the module's documentation.
pub fn upgrade(world: &Path, lock: SessionLock, progress: &Progress) -> Result<SessionLock, UpgradeError> {
    // The world is known by the name of its folder: `.` has one.
    let world = &std::path::absolute(world).map_err(|e| Error::io(world, e))?;
    let (data, version) = level_data(nbtio::read_dat(&world.join("level.dat"))?);
    crate::level::refuse_before_anvil(&data)?;
    if !rc_datafix::requires_file_fixing(version) {
        return Ok(lock);
    }
    if world.file_name().is_none() {
        return Err(Error::Refused(format!("{} has no name of its own", world.display())).into());
    }
    upgrade_with(world, lock, progress, RULES, version, has_hard_links)
}

/// [`upgrade`], unless what the world holds cannot be converted then: its files are left where they are.
pub fn upgrade_to_play(world: &Path, lock: SessionLock, progress: &Progress) -> Result<SessionLock, UpgradeError> {
    let (_, version) = level_data(nbtio::read_dat(&world.join("level.dat"))?);
    crate::level::refuse_unconverted(version)?;
    upgrade(world, lock, progress)
}

/// [`upgrade`] of a world opened without the screens (what a dedicated server does): no question
/// before or after it. An error is told to whoever opens the world.
pub(crate) fn unattended(world: &Path) -> Result<(), Error> {
    let lock = SessionLock::take(world)?;
    match upgrade_to_play(world, lock, &Progress::default()) {
        Ok(lock) => {
            lock.release();
            Ok(())
        }
        Err(e) => Err(Error::Refused(e.to_string())),
    }
}

/// The folder in which a cut upgrade left the upgraded `world`, whole, beside what is left of the old
/// one: the latest, when several upgrades were cut. A world by the name of `world` is then never to be
/// created without being asked for.
pub fn cut_upgrade_of(world: &Path) -> Option<String> {
    let world = std::path::absolute(world).ok()?;
    let base = crate::storage::sanitize_name(&swap::upgraded_name(world.file_name()?));
    let ours = |name: &str| {
        name.strip_prefix(&base).is_some_and(|rest| {
            let number = rest.strip_prefix(" (").and_then(|n| n.strip_suffix(')'));
            rest.is_empty() || number.is_some_and(|n| n.parse::<u32>().is_ok())
        })
    };
    let beside = std::fs::read_dir(world.parent()?).ok()?.flatten();
    let names = beside.filter_map(|entry| {
        let name = entry.file_name().into_string().ok().filter(|name| ours(name))?;
        let level = std::fs::metadata(entry.path().join("level.dat")).ok().filter(std::fs::Metadata::is_file)?;
        Some((level.modified().ok(), name))
    });
    names.max().map(|(_, name)| name)
}

/// Whether an upgrade was cut in this folder: without `level.dat`, it is what is left of a world.
pub(crate) fn was_cut_in(folder: &Path) -> bool {
    folder.join(WORK_FOLDER).is_dir()
}

fn upgrade_with(
    world: &Path,
    lock: SessionLock,
    progress: &Progress,
    rules: &[FileRule],
    version: i32,
    hard_links: fn(&Path) -> std::io::Result<bool>,
) -> Result<SessionLock, UpgradeError> {
    let work = world.join(WORK_FOLDER);
    let list = work.join(MOVE_LIST);
    if emptied_by_exchange(&work, &list)
        && let Some(new_world) = cut_upgrade_of(world)
    {
        let cause = Error::Refused("cut before it took the place of the old one".into());
        return Err(UpgradeError::FailedCleanup { new_world, cause });
    }
    if list.exists() {
        // The rules have run and files have begun to move: those that remain are moved, even when
        // the file system now has hard links.
        eprintln!("world upgrade: {} was interrupted, going on", world.display());
        return swap::exchange(world, lock, &resume::read(&list)?, Carry::Move);
    }

    // The game counts every version before its first moves of folders as 0.
    let from = if version < 4772 { 0 } else { version };
    let rules: Vec<&FileRule> = rules.iter().filter(|r| r.version > from && r.version <= CURRENT_VERSION).collect();
    if work.exists() {
        // Without a list, no file of the old world is in there.
        swap::remove_tree(&work).map_err(|e| Error::io(&work, e))?;
    }
    match prepare(world, &work, progress, &rules, hard_links) {
        Ok((moves, carry)) => swap::exchange(world, lock, &moves, carry),
        Err(e) => {
            swap::discard(&work);
            Err(e)
        }
    }
}

/// Whether the working folder is as an exchange leaves it once the new world has gone out of it: with
/// nothing in it, or the list of moves alone.
fn emptied_by_exchange(work: &Path, list: &Path) -> bool {
    std::fs::read_dir(work).is_ok_and(|mut entries| entries.all(|e| e.is_ok_and(|e| e.path() == list)))
}

/// Runs `rules` on the tree of the world and lays the new world out in `work`; the old world does
/// not change. Returns the files left to move, and how.
fn prepare(
    world: &Path,
    work: &Path,
    progress: &Progress,
    rules: &[&FileRule],
    hard_links: fn(&Path) -> std::io::Result<bool>,
) -> Result<(Vec<Move>, Carry), UpgradeError> {
    std::fs::create_dir(work).map_err(|e| Error::io(work, e))?;
    step();
    let mut upgrade = Upgrade { tree: Tree::of_world(world, work)?, progress, version: 0 };
    progress.set_work(Work::Files);
    progress.add_total(rules.iter().map(|r| r.operations.len() as u32).sum());
    progress.stages.total.store(rules.len() as u32, Ordering::Relaxed);
    for rule in rules {
        progress.stages.done.fetch_add(1, Ordering::Relaxed);
        upgrade.version = rule.version;
        for operation in rule.operations {
            progress.check_canceled()?;
            match operation {
                Operation::Move(from, to) => upgrade.tree.rename(from, to)?,
                Operation::Delete(path) => upgrade.tree.delete(path),
                Operation::Run(run) => run(&mut upgrade)?,
            }
            progress.finish(1);
        }
    }
    upgrade.finish_level()?;
    let moves = upgrade.tree.lay_out(&work.join(NEW_WORLD))?;
    if hard_links(work).map_err(|e| Error::io(work, e))? {
        return Ok((moves, Carry::Link));
    }
    resume::write(&work.join(MOVE_LIST), &moves)?;
    step();
    Ok((moves, Carry::Move))
}

/// An upgrade being prepared, as the operations of a file rule see it.
struct Upgrade<'a> {
    tree: Tree,
    progress: &'a Progress,
    /// Version of the running rule: the one content is converted to, and written as.
    version: i32,
}

impl Upgrade<'_> {
    /// `Data` of `level.dat`.
    fn read_level(&self) -> Result<Option<Nbt>, UpgradeError> {
        let Some(root) = self.read_nbt("level.dat")? else { return Ok(None) };
        let (mut data, version) = level_data(root);
        self.convert(FileKind::Level, &mut data, version)?;
        Ok(Some(data))
    }

    /// `level.dat` with this `Data`, and nothing else at its root.
    fn write_level(&mut self, mut data: Nbt) {
        set(&mut data, "DataVersion", Nbt::Int(self.version));
        self.write_or_report("level.dat", &Nbt::Compound(vec![("Data".into(), data)]));
    }

    /// `data` of a saved data file; empty when the file has none.
    fn read_saved_data(&self, path: &str, kind: SavedData) -> Result<Option<Nbt>, UpgradeError> {
        let Some(mut root) = self.read_nbt(path)? else { return Ok(None) };
        // Without a version, older than any: not what the reader of the running game assumes.
        let version = rc_datafix::data_version_or(&root, -1);
        self.convert(FileKind::SavedData(kind), &mut root, version)?;
        Ok(Some(take(root, "data").unwrap_or_else(|| Nbt::Compound(Vec::new()))))
    }

    /// A saved data file holding `data`, whatever its type.
    fn write_saved_data(&mut self, path: &str, data: Nbt) {
        let version = Nbt::Int(self.version);
        self.write_or_report(path, &Nbt::Compound(vec![("data".into(), data), ("DataVersion".into(), version)]));
    }

    fn write_player(&mut self, path: &str, mut player: Nbt) {
        set(&mut player, "DataVersion", Nbt::Int(self.version));
        self.write_or_report(path, &player);
    }

    /// Converts `data`, written by version `from`, to the version of the running rule.
    fn convert(&self, kind: FileKind, data: &mut Nbt, from: i32) -> Result<(), UpgradeError> {
        convert(kind, data, from, self.version)
    }

    /// A gzip NBT file; `None` when it is missing.
    fn read_nbt(&self, path: &str) -> Result<Option<Nbt>, UpgradeError> {
        self.tree.read(path)?.map(|bytes| read_compressed(path, &bytes)).transpose()
    }

    fn write_or_report(&mut self, path: &str, root: &Nbt) {
        if let Err(e) = self.write_nbt(path, root) {
            eprintln!("world upgrade: {path} not written: {e}");
        }
    }

    fn write_nbt(&mut self, path: &str, root: &Nbt) -> Result<(), UpgradeError> {
        self.tree.write(path, &nbtio::gzip(&nbtio::encode_root(root)))
    }

    /// The end of the upgrade: `level.dat` brought to the current version, and the two files the
    /// new world starts without.
    fn finish_level(&mut self) -> Result<(), UpgradeError> {
        let root = self.read_nbt("level.dat")?.ok_or_else(|| Error::Format("no level.dat".into()))?;
        if accounted_size(&root) > MAX_LEVEL_SIZE {
            return Err(UpgradeError::Unexpected("level.dat is too big".into()));
        }
        let (mut data, version) = level_data(root);
        convert(FileKind::Level, &mut data, version, CURRENT_VERSION)?;
        set(&mut data, "DataVersion", Nbt::Int(CURRENT_VERSION));
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64);
        set(&mut data, "LastPlayed", Nbt::Long(now));
        let version = Nbt::Compound(vec![
            ("Name".into(), Nbt::String(rc_data::game::VERSION.into())),
            ("Id".into(), Nbt::Int(CURRENT_VERSION)),
            ("Snapshot".into(), Nbt::Byte(0)),
            ("Series".into(), Nbt::String("main".into())),
        ]);
        set(&mut data, "Version", version);
        self.write_nbt("level.dat", &Nbt::Compound(vec![("Data".into(), data)]))?;
        self.tree.delete("level.dat_old");
        self.tree.delete("session.lock");
        Ok(())
    }
}

/// The root compound of a gzip NBT file, read as far as [`nbtio::gunzip_as_far`] goes. An error
/// before the content of the root aborts the upgrade; one inside it is unexpected.
fn read_compressed(path: &str, bytes: &[u8]) -> Result<Nbt, UpgradeError> {
    let (raw, damage) = nbtio::gunzip_as_far(bytes);
    match nbt::read_named(&mut Reader::new(&raw)) {
        Ok(Some((_, root @ Nbt::Compound(_)))) => Ok(root),
        Ok(_) => Err(Error::Format(format!("{path}: NBT root is not a compound")).into()),
        Err(e) => {
            let reason = damage.map_or_else(|| e.to_string(), |d| d.to_string());
            // The type of the root and the length of its name.
            if raw.len() < 3 {
                Err(Error::Format(format!("{path}: {reason}")).into())
            } else {
                Err(UpgradeError::Unexpected(format!("{path}: {reason}")))
            }
        }
    }
}

/// `Data` of a `level.dat` (empty when missing) and the version it was written with.
fn level_data(root: Nbt) -> (Nbt, i32) {
    let data = take(root, "Data").filter(|d| matches!(d, Nbt::Compound(_)));
    let data = data.unwrap_or_else(|| Nbt::Compound(Vec::new()));
    let version = rc_datafix::data_version(&data, FileKind::Level);
    (data, version)
}

/// Converts `data` from a version to another. Its `DataVersion` stays as it was, like the game's.
fn convert(kind: FileKind, data: &mut Nbt, from: i32, to: i32) -> Result<(), UpgradeError> {
    let written = data.get("DataVersion").cloned();
    converted(nbtio::upgrade_to(kind, data, from, to))?;
    match written {
        Some(version) => set(data, "DataVersion", version),
        None => nbtio::remove(data, "DataVersion"),
    }
    Ok(())
}

/// The data can be used, or the error its conversion stops the upgrade with.
fn converted(outcome: Outcome) -> Result<(), UpgradeError> {
    match outcome {
        Outcome::Current | Outcome::Newer(_) | Outcome::Upgraded(_) => Ok(()),
        Outcome::TooOld(version) => {
            Err(UpgradeError::Unsupported(format!("data version {version} needs tables of the installed game")))
        }
        Outcome::Failed(failure) => Err(UpgradeError::Unexpected(format!(
            "conversion of data version {} stopped at {}.{}: {}",
            failure.from, failure.version, failure.step, failure.reason
        ))),
    }
}

/// Size of a tag as the game counts it when it reads one with a limit.
fn accounted_size(tag: &Nbt) -> usize {
    let text = |t: &str| 2 * t.encode_utf16().count();
    match tag {
        Nbt::Byte(_) => 9,
        Nbt::Short(_) => 10,
        Nbt::Int(_) | Nbt::Float(_) => 12,
        Nbt::Long(_) | Nbt::Double(_) => 16,
        Nbt::ByteArray(a) => 24 + a.len(),
        Nbt::IntArray(a) => 24 + 4 * a.len(),
        Nbt::LongArray(a) => 24 + 8 * a.len(),
        Nbt::String(s) => 36 + text(s),
        Nbt::List(l) => 36 + l.iter().map(|v| 4 + accounted_size(v)).sum::<usize>(),
        Nbt::Compound(c) => 48 + c.iter().map(|(k, v)| 28 + text(k) + accounted_size(v) + 36).sum::<usize>(),
    }
}

/// Whether the file system of the world has hard links, tried with throwaway files. Its renames
/// are always atomic here: a rename that could not be would fail, it never becomes a copy.
fn has_hard_links(work: &Path) -> std::io::Result<bool> {
    let (file, link) = (work.join("hard_link_test"), work.join("hard_link_test_2"));
    std::fs::File::create_new(&file)?;
    let linked = std::fs::hard_link(&file, &link).is_ok();
    if linked {
        std::fs::remove_file(&link)?;
    }
    std::fs::remove_file(&file)?;
    Ok(linked)
}

#[cfg(test)]
thread_local! {
    /// Tests: changes on the disk left before the power goes out (a panic, which runs none of the
    /// code that puts things back).
    static STEPS_LEFT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// Called after each change on the disk.
fn step() {
    #[cfg(test)]
    STEPS_LEFT.with(|left| match left.get() {
        Some(0) => {
            left.set(None);
            std::panic::resume_unwind(Box::new("power cut"));
        }
        steps => left.set(steps.map(|n| n - 1)),
    });
}

#[cfg(test)]
mod tests_ecarts_am4;
#[cfg(test)]
mod tests_ecarts_am5;
#[cfg(test)]
mod tests_ecarts_am7;

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    /// Moves of files and folders, then a field of `level.dat` that becomes a file: what the
    /// game's rules are made of, at versions this crate converts already.
    const TEST_RULES: &[FileRule] = &[
        FileRule {
            version: 4950,
            operations: &[
                Operation::Move("region", "dimensions/minecraft/overworld/region"),
                Operation::Move("DIM-1/region", "dimensions/minecraft/the_nether/region"),
                Operation::Move("missing", "somewhere/else"),
                Operation::Delete("DIM-1"),
                Operation::Move("playerdata", "players/data"),
            ],
        },
        FileRule { version: 5000, operations: &[Operation::Run(gossip_out_of_level)] },
    ];

    fn gossip_out_of_level(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
        let Some(mut data) = upgrade.read_level()? else { return Ok(()) };
        // Converted, but still saying where it comes from.
        assert_eq!(data.get("DataVersion"), Some(&Nbt::Int(4903)));
        let gossip = data.get("gossip").cloned().unwrap_or(Nbt::Int(0));
        let file = "data/minecraft/gossip.dat";
        assert_eq!(upgrade.read_saved_data(file, SavedData::Weather)?, None);
        upgrade.write_saved_data(file, gossip.clone());
        assert_eq!(upgrade.read_saved_data(file, SavedData::Weather)?, Some(gossip));
        nbtio::remove(&mut data, "gossip");
        upgrade.write_level(data);
        Ok(())
    }

    pub(super) fn compound(fields: &[(&str, Nbt)]) -> Nbt {
        Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
    }

    /// The unchanged files of the test world: old place, new place.
    const FILES: [(&str, &str); 6] = [
        ("region/r.0.0.mca", "dimensions/minecraft/overworld/region/r.0.0.mca"),
        ("region/r.-1.0.mca", "dimensions/minecraft/overworld/region/r.-1.0.mca"),
        ("DIM-1/region/r.0.0.mca", "dimensions/minecraft/the_nether/region/r.0.0.mca"),
        ("playerdata/a.dat", "players/data/a.dat"),
        ("datapacks/pack/pack.mcmeta", "datapacks/pack/pack.mcmeta"),
        ("icon.png", "icon.png"),
    ];

    /// A world of data version 4903 in a `saves` folder of its own.
    pub(super) fn world(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rc-world-upgrade-{tag}-{}", std::process::id()));
        let world = rc_testdata::scratch(dir).join("saves").join("My World");
        for (old, _) in FILES {
            let file = world.join(old);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, old).unwrap();
        }
        std::fs::create_dir(world.join("empty")).unwrap();
        let fields = [("DataVersion", Nbt::Int(4903)), ("gossip", Nbt::Int(7)), ("LevelName", Nbt::String("w".into()))];
        write_level(&world, compound(&[("Data", compound(&fields)), ("beside", Nbt::Int(1))]));
        std::fs::write(world.join("level.dat_old"), "old").unwrap();
        world
    }

    /// A link to a folder; on Windows a junction, which needs no privilege.
    fn link_folder(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            // `absolute` gives the separators this command knows.
            let paths = [link, target].map(|path| std::path::absolute(path).unwrap());
            let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).args(paths).output().unwrap();
            assert!(made.status.success(), "{made:?}");
        }
    }

    fn write_level(world: &Path, root: Nbt) {
        std::fs::write(world.join("level.dat"), nbtio::gzip(&nbtio::encode_root(&root))).unwrap();
    }

    fn run(world: &Path, progress: &Progress, links: bool) -> Result<SessionLock, UpgradeError> {
        let lock = SessionLock::take(world).unwrap();
        let hard_links: fn(&Path) -> std::io::Result<bool> = if links { has_hard_links } else { |_| Ok(false) };
        upgrade_with(world, lock, progress, TEST_RULES, 4903, hard_links)
    }

    /// What is wrong with a world that should be the upgraded one.
    fn flaw(world: &Path) -> Option<String> {
        for (old, new) in FILES {
            match std::fs::read_to_string(world.join(new)) {
                Ok(text) if text == old => {}
                other => return Some(format!("{new}: {other:?}")),
            }
        }
        for gone in ["region", "DIM-1", "playerdata", "level.dat_old", WORK_FOLDER, "somewhere", tree::WRITE_TEST] {
            if world.join(gone).exists() {
                return Some(format!("{gone} is still there"));
            }
        }
        if !world.join("empty").is_dir() {
            return Some("the empty folder is gone".into());
        }
        let gossip = nbtio::read_dat(&world.join("data/minecraft/gossip.dat")).ok();
        if gossip != Some(compound(&[("data", Nbt::Int(7)), ("DataVersion", Nbt::Int(5000))])) {
            return Some(format!("gossip.dat: {gossip:?}"));
        }
        let Ok(root) = nbtio::read_dat(&world.join("level.dat")) else { return Some("level.dat does not read".into()) };
        let Some(data) = root.get("Data") else { return Some("level.dat has no Data".into()) };
        let version = data.get("Version").and_then(|v| v.get("Id"));
        let right = root.get("beside").is_none()
            && data.get("DataVersion") == Some(&Nbt::Int(CURRENT_VERSION))
            && version == Some(&Nbt::Int(CURRENT_VERSION))
            && data.get("LevelName").and_then(Nbt::as_str) == Some("w")
            && data.get("LastPlayed").and_then(Nbt::as_i64).is_some_and(|t| t > 0)
            && data.get("gossip").is_none();
        (!right).then(|| format!("level.dat: {root:?}"))
    }

    pub(super) fn assert_untouched(world: &Path) {
        for (old, _) in FILES {
            assert_eq!(std::fs::read_to_string(world.join(old)).unwrap(), old);
        }
        assert_eq!(std::fs::read_to_string(world.join("level.dat_old")).unwrap(), "old");
        let data = level_data(nbtio::read_dat(&world.join("level.dat")).unwrap());
        assert_eq!((data.1, data.0.get("gossip")), (4903, Some(&Nbt::Int(7))));
    }

    /// The worlds `My World upgraded`, `My World upgraded (1)`...
    fn upgraded_beside(world: &Path) -> Vec<PathBuf> {
        let saves = std::fs::read_dir(world.parent().unwrap()).unwrap();
        let worlds = saves.map(|e| e.unwrap().path());
        worlds.filter(|w| w.file_name().unwrap().to_str().unwrap().starts_with("My World upgraded")).collect()
    }

    #[test]
    fn world_replaced_by_the_upgraded_one() {
        for links in [true, false] {
            let world = world(&format!("whole-{links}"));
            // Left by an upgrade cut before any file moved.
            std::fs::create_dir_all(world.join("filefix/cow")).unwrap();
            let progress = Progress::default();
            let lock = run(&world, &progress, links).unwrap();
            assert_eq!(flaw(&world), None, "hard links: {links}");
            assert!(SessionLock::is_locked(&world));
            lock.release();
            assert_eq!(std::fs::read_dir(world.parent().unwrap()).unwrap().count(), 1);
            let counts = |c: &Count| (c.done(), c.total());
            assert_eq!(counts(&progress.operations), (6, 6));
            assert_eq!(counts(&progress.stages), (2, 2));
        }
    }

    /// The power goes out after each change on the disk in turn, then the world is opened again:
    /// at no point is anything lost, here or in the `upgraded` folder the world list shows.
    #[test]
    fn cut_at_every_step() {
        for links in [true, false] {
            for steps in 0.. {
                let world = world(&format!("cut-{links}"));
                STEPS_LEFT.set(Some(steps));
                let done = catch_unwind(AssertUnwindSafe(|| run(&world, &Progress::default(), links)));
                STEPS_LEFT.set(None);
                if let Ok(result) = done {
                    result.unwrap();
                    assert_eq!(flaw(&world), None);
                    assert!(steps > 25, "{steps} steps only");
                    break;
                }
                let context = format!("hard links: {links}, cut after {steps} steps");
                if flaw(&world).is_none() {
                    // The exchange was over: only the old folder was still to be deleted.
                    continue;
                }
                let left = upgraded_beside(&world);
                if left.is_empty() {
                    if !world.join(WORK_FOLDER).join(MOVE_LIST).exists() {
                        assert_untouched(&world);
                    }
                    run(&world, &Progress::default(), links).unwrap();
                    assert_eq!(flaw(&world), None, "{context}");
                    continue;
                }
                // The world list shows the upgraded world. The old one, which may have lost its files,
                // is not upgraded into an empty one: the player is told the name of the other.
                let name = left[0].file_name().unwrap().to_str().unwrap();
                assert_eq!(cut_upgrade_of(&world).as_deref(), Some(name), "{context}");
                if world.join("level.dat").exists() {
                    let error = run(&world, &Progress::default(), links).map(SessionLock::release).unwrap_err();
                    let named = matches!(&error, UpgradeError::FailedCleanup { new_world, .. } if new_world == name);
                    assert!(named, "{context}: {error}");
                }
                assert_eq!(upgraded_beside(&world), left, "{context}");
                assert_eq!(flaw(&left[0]), None, "{context}");
            }
        }
    }

    #[test]
    fn nothing_changes_on_an_error() {
        let stopped = |world: &Path, progress: &Progress| {
            let error = run(world, progress, true).map(SessionLock::release).unwrap_err();
            assert_untouched(world);
            assert!(!world.join(WORK_FOLDER).exists() && upgraded_beside(world).is_empty(), "{error}");
            // The lock is free again.
            SessionLock::take(world).unwrap().release();
            error
        };

        let canceled = Progress::default();
        canceled.cancel();
        assert!(matches!(stopped(&world("canceled"), &canceled), UpgradeError::Canceled));

        let taken = world("taken");
        std::fs::create_dir_all(taken.join("players/data")).unwrap();
        let error = stopped(&taken, &Progress::default());
        assert!(matches!(&error, UpgradeError::TargetExists(p) if p == "players/data"), "{error}");
        std::fs::remove_dir_all(taken.join("players")).unwrap();
        std::fs::write(taken.join("players"), "a file").unwrap();
        assert!(matches!(stopped(&taken, &Progress::default()), UpgradeError::TargetExists(_)));
    }

    #[test]
    fn a_bad_level_leaves_the_world_as_it_is() {
        let world = world("level");
        let level = world.join("level.dat");
        let good = std::fs::read(&level).unwrap();
        let big = compound(&[("DataVersion", Nbt::Int(4903)), ("mod", Nbt::ByteArray(vec![0; MAX_LEVEL_SIZE]))]);
        let big = nbtio::gzip(&nbtio::encode_root(&compound(&[("Data", big)])));
        for (bytes, aborted) in
            [(&b"text"[..], true), (&b""[..], true), (&good[..good.len() - 12], false), (&big[..], false)]
        {
            std::fs::write(&level, bytes).unwrap();
            let error = run(&world, &Progress::default(), true).map(SessionLock::release).unwrap_err();
            let expected = if aborted {
                matches!(error, UpgradeError::Aborted(_))
            } else {
                matches!(error, UpgradeError::Unexpected(_))
            };
            assert!(expected, "{error}");
            assert_eq!(std::fs::read(&level).unwrap(), bytes);
            assert!(!world.join(WORK_FOLDER).exists() && world.join("region").exists());
        }
    }

    #[test]
    fn a_link_in_the_world_stops_the_upgrade() {
        let world = world("link");
        let outside = world.with_file_name("outside");
        std::fs::create_dir(&outside).unwrap();
        link_folder(&outside, &world.join("data"));
        let error = run(&world, &Progress::default(), true).map(SessionLock::release).unwrap_err();
        assert!(matches!(&error, UpgradeError::Link(p) if p.ends_with("data")), "{error}");
        assert_untouched(&world);
    }

    /// Whatever has the name of the working folder makes room for it; what a link leads to stays.
    #[test]
    fn the_working_folder_takes_its_place() {
        let blocked = world("work-file");
        std::fs::write(blocked.join(WORK_FOLDER), "a file").unwrap();
        run(&blocked, &Progress::default(), true).unwrap().release();
        assert_eq!(flaw(&blocked), None);

        let linked = world("work-link");
        let outside = linked.with_file_name("outside");
        std::fs::create_dir_all(outside.join("folder")).unwrap();
        std::fs::write(outside.join("folder/file"), "not ours").unwrap();
        link_folder(&outside, &linked.join(WORK_FOLDER));
        run(&linked, &Progress::default(), true).unwrap().release();
        assert_eq!(flaw(&linked), None);
        assert_eq!(std::fs::read_to_string(outside.join("folder/file")).unwrap(), "not ours");
    }

    /// Like in the game, the upgrade goes on without a file its rules cannot write, and nothing that
    /// was in the way is lost.
    #[test]
    fn a_file_that_cannot_be_written_is_skipped() {
        fn weather_out_of_level(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
            let Some(mut data) = upgrade.read_level()? else { return Ok(()) };
            upgrade.write_saved_data("data/minecraft/weather.dat", Nbt::Int(7));
            nbtio::remove(&mut data, "gossip");
            upgrade.write_level(data);
            Ok(())
        }
        const RULE: &[FileRule] = &[FileRule { version: 5000, operations: &[Operation::Run(weather_out_of_level)] }];
        // A file where a folder is needed, then a folder where the file goes.
        for kept in ["data/minecraft", "data/minecraft/weather.dat/inside"] {
            let world = world("unwritable");
            std::fs::create_dir_all(world.join(kept).parent().unwrap()).unwrap();
            std::fs::write(world.join(kept), "kept").unwrap();
            let lock = SessionLock::take(&world).unwrap();
            upgrade_with(&world, lock, &Progress::default(), RULE, 4903, has_hard_links).unwrap().release();
            assert_eq!(std::fs::read_to_string(world.join(kept)).unwrap(), "kept");
            let (data, version) = level_data(nbtio::read_dat(&world.join("level.dat")).unwrap());
            assert_eq!((data.get("gossip"), version), (None, CURRENT_VERSION), "{kept}");
        }
    }

    #[test]
    fn files_read_as_far_as_the_game_reads_them() {
        let root = compound(&[("a", Nbt::Int(1))]);
        let good = nbtio::gzip(&nbtio::encode_root(&root));
        let body = good.len() - 8;
        let bad_checksum: Vec<u8> = good.iter().enumerate().map(|(i, b)| if i < body { *b } else { !b }).collect();
        for bytes in [&good[..], &good[..body], &bad_checksum[..], &[&good[..], &b"added"[..]].concat()[..]] {
            assert_eq!(read_compressed("file", bytes).unwrap(), root);
        }
        // Nothing, or something else than a compound: a list, no tag at all.
        let others = [&b""[..], &[10], &[0], &[9, 0, 0, 3, 0, 0, 0, 0]].map(nbtio::gzip);
        for bytes in [&b""[..], b"text", &good[..2], &good[..5]].into_iter().chain(others.iter().map(|o| &o[..])) {
            let error = read_compressed("file", bytes).unwrap_err();
            assert!(matches!(error, UpgradeError::Aborted(_)), "{bytes:?}: {error}");
        }
        let cut = read_compressed("file", &nbtio::gzip(&[10, 0, 0, 3, 0]));
        assert!(matches!(cut, Err(UpgradeError::Unexpected(_))));
    }

    /// A list that does not read keeps the files that may already have moved.
    #[test]
    fn a_damaged_list_deletes_nothing() {
        let world = world("list");
        let work = world.join(WORK_FOLDER);
        std::fs::create_dir_all(work.join(NEW_WORLD)).unwrap();
        std::fs::write(work.join(NEW_WORLD).join("r.0.0.mca"), "the only copy").unwrap();
        std::fs::write(work.join(MOVE_LIST), "{ \"moves\": [").unwrap();
        let error = run(&world, &Progress::default(), true).map(SessionLock::release).unwrap_err();
        assert!(matches!(error, UpgradeError::Unexpected(_)), "{error}");
        assert!(work.join(NEW_WORLD).join("r.0.0.mca").exists() && work.join(MOVE_LIST).exists());
    }

    /// The bar of the progress screen counts these.
    #[test]
    fn rules_and_operations_of_the_game() {
        let rules: Vec<(i32, usize)> = RULES.iter().map(|r| (r.version, r.operations.len())).collect();
        assert_eq!(rules, [(1493, 1), (4772, 1), (4772, 8), (4772, 3), (4772, 1), (4772, 21), (4773, 1), (4899, 1)]);
    }

    #[test]
    fn a_world_too_old_is_refused() {
        let world = world("too-old");
        let version = Nbt::Int(nbtio::UNCONVERTED);
        write_level(&world, compound(&[("Data", compound(&[("DataVersion", version)]))]));
        let level = std::fs::read(world.join("level.dat")).unwrap();
        let result = upgrade(&world, SessionLock::take(&world).unwrap(), &Progress::default());
        assert!(matches!(result.map(SessionLock::release), Err(UpgradeError::Unsupported(_))));
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), level);
        assert!(!world.join(WORK_FOLDER).exists() && world.join("region").exists());
        SessionLock::take(&world).unwrap().release();
    }

    #[test]
    fn a_world_up_to_date_is_left_alone() {
        let world = world("current");
        upgrade(&world, SessionLock::take(&world).unwrap(), &Progress::default()).unwrap().release();
        assert_untouched(&world);
    }

    #[test]
    fn progress_of_a_rule_that_counts_chunks() {
        let progress = Progress::default();
        progress.set_work(Work::Files);
        progress.add_total(37);
        progress.set_work(Work::LegacyStructures);
        progress.add_total(100);
        progress.finish(8);
        let counts = |c: &Count| (c.done(), c.total());
        assert_eq!((progress.work(), counts(&progress.work_operations)), (Work::LegacyStructures, (8, 100)));
        assert_eq!(counts(&progress.operations), (8, 137));
        progress.set_work(Work::Files);
        assert_eq!((progress.work(), counts(&progress.work_operations)), (Work::Files, (0, 0)));
    }

    #[test]
    fn size_counted_like_the_games() {
        // Compound 48, entry 28 + 2 per letter + 36, int 12, list 36 + 4 per element, text 36.
        let list = Nbt::List(vec![Nbt::String("ab".into()), Nbt::String("".into())]);
        assert_eq!(accounted_size(&compound(&[("a", Nbt::Int(1))])), 48 + 28 + 2 + 12 + 36);
        assert_eq!(accounted_size(&list), 36 + 2 * 4 + (36 + 4) + 36);
        assert_eq!(accounted_size(&Nbt::LongArray(vec![0; 3])), 24 + 24);
    }
}
