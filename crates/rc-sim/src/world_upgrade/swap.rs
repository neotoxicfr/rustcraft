//! The prepared world takes the place of the old one, by renames: first the unchanged files join
//! it, then it leaves the working folder for `<world> upgraded`, the old folder steps aside as
//! `<world> OUTDATED`, and the new one takes its name.

use std::path::Path;

use super::resume::Move;
use super::{MOVE_LIST, NEW_WORLD, UpgradeError, WORK_FOLDER, step};
use crate::Error;
use crate::lock::SessionLock;
use crate::storage::find_available_name;

/// How the unchanged files join the new world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Carry {
    /// Hard links: the old world stays whole until the new one is.
    Link,
    /// Moves, on a file system without hard links; the list of moves is already on the disk.
    Move,
}

/// The name the new world of the folder `world` takes, before the characters it cannot have are
/// replaced and a number is added.
pub(super) fn upgraded_name(world: &std::ffi::OsStr) -> String {
    format!("{} upgraded", world.to_string_lossy())
}

/// Exchanges `world` with the new world prepared in its working folder. The lock is released for
/// the time of the exchange and taken again in the new world.
///
/// Until the new world has left the working folder, an error puts everything back as it was. What
/// could not be put back stays in the working folder with the list, for the next opening to finish.
pub(super) fn exchange(
    world: &Path,
    lock: SessionLock,
    moves: &[Move],
    carry: Carry,
) -> Result<SessionLock, UpgradeError> {
    let work = world.join(WORK_FOLDER);
    let new_world = work.join(NEW_WORLD);
    let list = work.join(MOVE_LIST);
    let saves = world.parent().unwrap_or_else(|| Path::new(""));
    let name = world.file_name().unwrap_or_default().to_string_lossy();
    let upgraded_name = find_available_name(saves, &upgraded_name(world.file_name().unwrap_or_default()), "");
    let upgraded = saves.join(&upgraded_name);
    let outdated = saves.join(find_available_name(saves, &format!("{name} OUTDATED"), ""));

    let joined = match carry {
        Carry::Link => link_files(world, &new_world, moves),
        Carry::Move => move_files(world, &new_world, moves),
    };
    if let Err(e) = joined.and_then(|()| rename(&new_world, &upgraded)) {
        if carry == Carry::Link || move_back(world, &new_world, moves) {
            // The list first: it would promise files that are being deleted.
            let _ = std::fs::remove_file(&list);
            discard(&work);
        }
        return Err(e.into());
    }
    if carry == Carry::Move {
        remove_file(&list);
    }

    // The new world is complete. Without its `level.dat`, the old folder is no longer a world.
    remove_file(&world.join("level.dat"));
    remove_file(&world.join("level.dat_old"));
    lock.release();
    let failed = |name: &str, cause| UpgradeError::FailedCleanup { new_world: name.to_owned(), cause };
    if let Err(e) = rename(world, &outdated) {
        eprintln!("world upgrade: old folder not set aside, deleted instead: {e}");
        remove_tree(world).map_err(|e| failed(&upgraded_name, Error::io(world, e)))?;
    }
    rename(&upgraded, world).map_err(|e| failed(&upgraded_name, e))?;
    let lock = SessionLock::take(world).map_err(|e| failed(&name, e))?;
    if outdated.exists() {
        discard(&outdated);
    }
    Ok(lock)
}

fn link_files(world: &Path, new_world: &Path, moves: &[Move]) -> Result<(), Error> {
    for m in moves {
        let (from, to) = (world.join(&m.from), new_world.join(&m.to));
        if !to.exists() {
            std::fs::hard_link(&from, &to).map_err(|e| Error::io(&from, e))?;
            step();
        }
    }
    Ok(())
}

/// Moves already done before a cut are skipped; a file that is in neither place is an error.
fn move_files(world: &Path, new_world: &Path, moves: &[Move]) -> Result<(), Error> {
    for m in moves {
        let (from, to) = (world.join(&m.from), new_world.join(&m.to));
        if from.exists() || !to.exists() {
            rename(&from, &to)?;
        }
    }
    Ok(())
}

/// Undoes [`move_files`], each move tried up to 10 times. Whether every file is back.
fn move_back(world: &Path, new_world: &Path, moves: &[Move]) -> bool {
    let mut all = true;
    for m in moves {
        let (from, to) = (world.join(&m.from), new_world.join(&m.to));
        if (to.exists() || !from.exists()) && !(0..10).any(|_| std::fs::rename(&to, &from).is_ok()) {
            eprintln!("world upgrade: {} could not be moved back to {}", to.display(), from.display());
            all = false;
        }
    }
    all
}

#[cfg(test)]
thread_local! {
    /// Tests: names whose renames fail, like those of a folder another program has open.
    static STUCK: std::cell::Cell<&'static [&'static str]> = const { std::cell::Cell::new(&[]) };
}

fn rename(from: &Path, to: &Path) -> Result<(), Error> {
    #[cfg(test)]
    if STUCK.get().iter().any(|name| from.ends_with(name)) {
        return Err(Error::io(from, std::io::ErrorKind::PermissionDenied.into()));
    }
    std::fs::rename(from, to).map_err(|e| Error::io(from, e))?;
    step();
    Ok(())
}

/// A file that may be missing; a failure is only reported.
fn remove_file(path: &Path) {
    if path.exists()
        && let Err(e) = std::fs::remove_file(path)
    {
        eprintln!("world upgrade: {} not deleted: {e}", path.display());
    }
    step();
}

/// Deletes a folder nothing depends on any more; a failure is only reported.
pub(super) fn discard(folder: &Path) {
    if let Err(e) = remove_tree(folder) {
        eprintln!("world upgrade: {} not deleted: {e}", folder.display());
    }
}

/// Deletes a folder with all it holds, links themselves and never their targets, `folder` included:
/// a file or a link of this name is deleted alone. A file that resists does not keep the others;
/// the error is that of a second pass.
pub(super) fn remove_tree(folder: &Path) -> std::io::Result<()> {
    fn sweep(folder: &Path) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                sweep(&path);
            } else {
                let _ = remove_entry(&path);
            }
        }
        let _ = std::fs::remove_dir(folder);
        step();
    }
    if !std::fs::symlink_metadata(folder)?.is_dir() {
        return remove_entry(folder);
    }
    sweep(folder);
    if folder.exists() { std::fs::remove_dir_all(folder) } else { Ok(()) }
}

/// Deletes a file or a link. A link to a folder is removed like a folder on Windows.
fn remove_entry(path: &Path) -> std::io::Result<()> {
    let removed = std::fs::remove_file(path).or_else(|e| std::fs::remove_dir(path).map_err(|_| e));
    step();
    removed
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::tests::{assert_untouched, world};
    use super::*;

    /// A new world with one file in it.
    fn prepare(world: &Path) {
        let new_world = world.join(WORK_FOLDER).join(NEW_WORLD);
        std::fs::create_dir_all(&new_world).unwrap();
        std::fs::write(new_world.join("level.dat"), "new").unwrap();
    }

    /// [`prepare`], and the moves of two files of the old world: the folder of the second is missing
    /// in the new one, so that it can be neither linked nor moved.
    fn half_prepared(world: &Path) -> [Move; 2] {
        prepare(world);
        let moved = |from: &str, to: &str| Move { from: from.into(), to: to.into() };
        [moved("icon.png", "icon.png"), moved("playerdata/a.dat", "players/data/a.dat")]
    }

    fn exchange_fails(world: &Path, moves: &[Move], carry: Carry) {
        let result = exchange(world, SessionLock::take(world).unwrap(), moves, carry);
        assert!(matches!(result.map(SessionLock::release), Err(UpgradeError::Aborted(_))));
        assert_eq!(std::fs::read_dir(world.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn files_go_back_when_one_does_not_move() {
        for carry in [Carry::Link, Carry::Move] {
            let world = world(&format!("back-{carry:?}"));
            let moves = half_prepared(&world);
            super::super::resume::write(&world.join(WORK_FOLDER).join(MOVE_LIST), &moves).unwrap();
            exchange_fails(&world, &moves, carry);
            assert_untouched(&world);
            assert!(!world.join(WORK_FOLDER).exists());
        }
    }

    /// A file found in neither place: what can go back does, and nothing is deleted.
    #[test]
    fn a_lost_file_keeps_the_prepared_world() {
        let world = world("lost");
        let mut moves = half_prepared(&world);
        moves[1].from = "nowhere".into();
        let list = world.join(WORK_FOLDER).join(MOVE_LIST);
        super::super::resume::write(&list, &moves).unwrap();
        exchange_fails(&world, &moves, Carry::Move);
        assert_untouched(&world);
        let kept: [PathBuf; 2] = [list, world.join(WORK_FOLDER).join(NEW_WORLD).join("level.dat")];
        assert!(kept.iter().all(|path| path.exists()));
    }

    /// [`exchange`] of a prepared world while the folders named `stuck` cannot be renamed.
    fn exchange_stuck(world: &Path, stuck: &'static [&'static str]) -> Result<(), UpgradeError> {
        prepare(world);
        STUCK.set(stuck);
        let result = exchange(world, SessionLock::take(world).unwrap(), &[], Carry::Link);
        STUCK.set(&[]);
        result.map(SessionLock::release)
    }

    #[test]
    fn an_old_folder_that_does_not_move_is_deleted() {
        let world = world("stuck");
        exchange_stuck(&world, &["My World"]).unwrap();
        assert_eq!(std::fs::read_to_string(world.join("level.dat")).unwrap(), "new");
        assert!(!world.join("region").exists());
        assert_eq!(std::fs::read_dir(world.parent().unwrap()).unwrap().count(), 1);
    }

    /// The name to look for is given, and nothing of the two worlds is deleted.
    #[test]
    fn a_new_world_that_does_not_take_its_place_is_named() {
        let world = world("beside");
        let error = exchange_stuck(&world, &["My World upgraded"]).unwrap_err();
        let UpgradeError::FailedCleanup { new_world, .. } = &error else { panic!("{error}") };
        assert_eq!(new_world, "My World upgraded");
        let level = world.with_file_name(new_world).join("level.dat");
        assert_eq!(std::fs::read_to_string(level).unwrap(), "new");
        let old = world.with_file_name("My World OUTDATED");
        assert!(!world.exists() && old.join("region/r.0.0.mca").exists() && !old.join("level.dat").exists());
    }

    #[test]
    fn dots_leave_the_names_beside_the_world() {
        let world = world("dots");
        let dotted = world.with_file_name("My.World");
        std::fs::rename(&world, &dotted).unwrap();
        prepare(&dotted);
        // Both names are taken: others are found, and these folders are left alone.
        for taken in ["My_World upgraded", "My_World OUTDATED"] {
            std::fs::create_dir(dotted.with_file_name(taken)).unwrap();
        }
        let lock = SessionLock::take(&dotted).unwrap();
        exchange(&dotted, lock, &[], Carry::Link).unwrap().release();
        assert_eq!(std::fs::read_to_string(dotted.join("level.dat")).unwrap(), "new");
        assert_eq!(std::fs::read_dir(dotted.parent().unwrap()).unwrap().count(), 3);
    }
}
