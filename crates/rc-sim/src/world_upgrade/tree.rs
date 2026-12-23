//! The world being upgraded, as a tree in memory: moving, deleting and rewriting files changes the
//! tree only, never the world. A file is copied apart the first time it is written; the others
//! are remembered by their place in the old world and join the new one at the very end.
//!
//! Paths are relative to the world, with `/` separators. Names are compared exactly, case
//! included, whatever the file system.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use super::resume::Move;
use super::{UpgradeError, step};
use crate::Error;
use crate::region::{self, RegionFile};

type Folder = BTreeMap<OsString, Node>;

enum Node {
    Folder(Folder),
    /// A file left as it is: its path in the old world, relative to it.
    Old(PathBuf),
    /// A new or changed file: its copy apart.
    Copy(PathBuf),
}

/// The file a folder is tried with ([`check_folder_writable`]).
pub(super) const WRITE_TEST: &str = "rustcraft_write_test";

pub(super) struct Tree {
    world: PathBuf,
    /// Folder of the copies, `cow` in the working folder.
    copies: PathBuf,
    copy_count: u32,
    root: Folder,
}

impl Tree {
    /// The tree of `world` as it is on the disk, `work` (the working folder inside it) left out.
    /// A link anywhere in it (a Windows junction is one), or a file or folder that cannot be written,
    /// stops the upgrade.
    pub(super) fn of_world(world: &Path, work: &Path) -> Result<Tree, UpgradeError> {
        let kind = std::fs::symlink_metadata(world).map_err(|e| Error::io(world, e))?.file_type();
        if !kind.is_dir() {
            return Err(UpgradeError::Link(world.to_owned()));
        }
        let root = read_folder(world, Path::new(""), work)?;
        let copies = work.join("cow");
        create_dir(&copies)?;
        Ok(Tree { world: world.to_owned(), copies, copy_count: 0, root })
    }

    pub(super) fn exists(&self, path: &str) -> bool {
        self.node(path).is_some()
    }

    /// Names in a folder, sorted; none when it is missing or is a file. A name that is not text is
    /// left out: no rule knows it.
    pub(super) fn names(&self, folder: &str) -> Vec<String> {
        self.names_where(folder, |_| true)
    }

    /// Names of the folders directly in a folder.
    pub(super) fn folders(&self, folder: &str) -> Vec<String> {
        self.names_where(folder, |node| matches!(node, Node::Folder(_)))
    }

    /// Moves a file, or a folder with all it holds, creating the parents of its new place. Nothing
    /// when it is missing; the upgrade stops when the place is taken: folders are never merged.
    pub(super) fn rename(&mut self, from: &str, to: &str) -> Result<(), UpgradeError> {
        if self.exists(from) && self.exists(to) {
            return Err(UpgradeError::TargetExists(to.to_owned()));
        }
        match self.take(from) {
            Some(node) => self.put(to, node),
            None => Ok(()),
        }
    }

    /// Moves, within `folder`, every entry to which `new_name` gives another name (it may hold
    /// `/`). The names are listed once, before the first move.
    pub(super) fn rename_matching(
        &mut self,
        folder: &str,
        new_name: impl Fn(&str) -> Option<String>,
    ) -> Result<(), UpgradeError> {
        for name in self.names(folder) {
            if let Some(new) = new_name(&name) {
                self.rename(&format!("{folder}/{name}"), &format!("{folder}/{new}"))?;
            }
        }
        Ok(())
    }

    /// Deletes a file, or a folder that is empty but for a `.DS_Store`. Any other folder stays,
    /// which is no error.
    pub(super) fn delete(&mut self, path: &str) {
        if let Some(Node::Folder(folder)) = self.node(path) {
            let left = folder.len() - usize::from(folder.contains_key(OsStr::new(".DS_Store")));
            if left > 0 {
                eprintln!("world upgrade: {path} is not empty, kept");
                return;
            }
        }
        self.take(path);
    }

    /// The bytes of a file; `None` when it is missing.
    pub(super) fn read(&self, path: &str) -> Result<Option<Vec<u8>>, UpgradeError> {
        let Some(node) = self.node(path) else { return Ok(None) };
        let file = self.stored(node).ok_or_else(|| Error::Format(format!("{path} is a folder")))?;
        Ok(Some(std::fs::read(&file).map_err(|e| Error::io(&file, e))?))
    }

    /// Writes a file apart, forced to the disk, in the place of the one that was there; its
    /// parents are created. A folder is never replaced. On an error, the tree is what it is in the
    /// game: the old file when it could not be copied, else the new one, cut where the disk was full.
    pub(super) fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), UpgradeError> {
        self.folder_mut(split(path).0)?;
        let copy = match self.node(path) {
            Some(Node::Folder(_)) => return Err(Error::Format(format!("{path} is a folder")).into()),
            Some(Node::Copy(copy)) => copy.clone(),
            Some(Node::Old(old)) => {
                let old = self.world.join(old);
                let copy = self.next_copy();
                std::fs::copy(&old, &copy).map_err(|e| Error::io(&old, e))?;
                step();
                copy
            }
            None => self.next_copy(),
        };
        let mut file = std::fs::File::create(&copy).map_err(|e| Error::io(&copy, e))?;
        self.put(path, Node::Copy(copy.clone()))?;
        step();
        file.write_all(bytes).and_then(|()| region::sync_file(&file)).map_err(|e| Error::io(&copy, e))?;
        step();
        Ok(())
    }

    /// Runs `edit` on a copy of the region file of region (`rx`, `rz`) in `folder`, its chunks
    /// stored in files of their own (`c.<x>.<z>.mcc`) copied with it; what `edit` leaves takes
    /// their place in the tree. Whether there was such a region: without one, nothing is created.
    pub(super) fn edit_region(
        &mut self,
        folder: &str,
        (rx, rz): (i32, i32),
        edit: impl FnOnce(&mut RegionFile) -> Result<(), UpgradeError>,
    ) -> Result<bool, UpgradeError> {
        let name = region::region_name(rx << 5, rz << 5);
        let Some(Node::Old(_) | Node::Copy(_)) = self.node(&format!("{folder}/{name}")) else { return Ok(false) };
        let mut files = self.names(folder);
        files.retain(|n| *n == name || external_region(n) == Some((rx, rz)));
        let dir = self.next_copy();
        create_dir(&dir)?;
        for file in &files {
            let Some(from) = self.node(&format!("{folder}/{file}")).and_then(|n| self.stored(n)) else { continue };
            std::fs::copy(&from, dir.join(file)).map_err(|e| Error::io(&from, e))?;
        }
        step();
        let path = dir.join(&name);
        let mut region = RegionFile::open(&path, true).map_err(|e| Error::io(&path, e))?;
        edit(&mut region)?;
        region.close().map_err(|e| Error::io(&path, e))?;
        step();
        for file in &files {
            self.take(&format!("{folder}/{file}"));
        }
        for entry in std::fs::read_dir(&dir).map_err(|e| Error::io(&dir, e))? {
            let entry = entry.map_err(|e| Error::io(&dir, e))?;
            self.put(&format!("{folder}/{}", entry.file_name().to_string_lossy()), Node::Copy(entry.path()))?;
        }
        Ok(true)
    }

    /// Creates the new world: every folder of the tree, empty ones included, and the new or
    /// changed files. The files left as they are remain to be moved.
    pub(super) fn lay_out(self, new_world: &Path) -> Result<Vec<Move>, UpgradeError> {
        create_dir(new_world)?;
        let mut moves = Vec::new();
        lay_out(self.root, Path::new(""), new_world, &mut moves)?;
        std::fs::remove_dir_all(&self.copies).map_err(|e| Error::io(&self.copies, e))?;
        Ok(moves)
    }

    fn node(&self, path: &str) -> Option<&Node> {
        let (folder, name) = split(path);
        self.folder(folder)?.get(OsStr::new(name))
    }

    fn folder(&self, path: &str) -> Option<&Folder> {
        let mut folder = &self.root;
        for name in names(path) {
            match folder.get(OsStr::new(name)) {
                Some(Node::Folder(inner)) => folder = inner,
                _ => return None,
            }
        }
        Some(folder)
    }

    fn names_where(&self, folder: &str, keep: impl Fn(&Node) -> bool) -> Vec<String> {
        let entries = self.folder(folder).into_iter().flatten();
        entries.filter(|(_, node)| keep(node)).filter_map(|(name, _)| name.to_str().map(str::to_owned)).collect()
    }

    /// Where the bytes of a file are; `None` for a folder.
    fn stored(&self, node: &Node) -> Option<PathBuf> {
        match node {
            Node::Folder(_) => None,
            Node::Old(path) => Some(self.world.join(path)),
            Node::Copy(path) => Some(path.clone()),
        }
    }

    fn take(&mut self, path: &str) -> Option<Node> {
        let (parents, name) = split(path);
        let mut folder = &mut self.root;
        for parent in names(parents) {
            match folder.get_mut(OsStr::new(parent)) {
                Some(Node::Folder(inner)) => folder = inner,
                _ => return None,
            }
        }
        folder.remove(OsStr::new(name))
    }

    fn put(&mut self, path: &str, node: Node) -> Result<(), UpgradeError> {
        let (parents, name) = split(path);
        self.folder_mut(parents)?.insert(OsString::from(name), node);
        Ok(())
    }

    /// A folder, created with its parents when missing.
    fn folder_mut(&mut self, path: &str) -> Result<&mut Folder, UpgradeError> {
        let mut folder = &mut self.root;
        let mut names = names(path).peekable();
        while let Some(name) = names.next() {
            match folder.entry(OsString::from(name)).or_insert_with(|| Node::Folder(Folder::new())) {
                Node::Folder(inner) => folder = inner,
                // A file where the folder goes "already exists" for the game; one higher up is any error.
                _ if names.peek().is_none() => return Err(UpgradeError::TargetExists(path.to_owned())),
                _ => return Err(Error::Format(format!("{path}: a file is in the way")).into()),
            }
        }
        Ok(folder)
    }

    fn next_copy(&mut self) -> PathBuf {
        self.copy_count += 1;
        self.copies.join(format!("tmp_{}", self.copy_count))
    }
}

/// The names along a path; none for the world itself (`""`).
fn names(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|name| !name.is_empty())
}

/// The folder and the name of a path.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// Region of the chunk whose external file has this name.
fn external_region(name: &str) -> Option<(i32, i32)> {
    let (x, z) = name.strip_prefix("c.")?.strip_suffix(".mcc")?.split_once('.')?;
    Some((x.parse::<i32>().ok()? >> 5, z.parse::<i32>().ok()? >> 5))
}

fn create_dir(path: &Path) -> Result<(), UpgradeError> {
    std::fs::create_dir(path).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => taken(path),
        _ => Error::io(path, e).into(),
    })?;
    step();
    Ok(())
}

fn taken(path: &Path) -> UpgradeError {
    UpgradeError::TargetExists(path.display().to_string())
}

/// The entries of the folder `dir` (relative) of `world`, links not followed, `skipped` left out.
fn read_folder(world: &Path, dir: &Path, skipped: &Path) -> Result<Folder, UpgradeError> {
    let real = world.join(dir);
    // Before the entries are listed: the file it leaves when it is cut is not one of them.
    check_folder_writable(&real)?;
    let mut folder = Folder::new();
    for entry in std::fs::read_dir(&real).map_err(|e| Error::io(&real, e))? {
        let entry = entry.map_err(|e| Error::io(&real, e))?;
        let path = entry.path();
        if path == skipped {
            continue;
        }
        let kind = entry.file_type().map_err(|e| Error::io(&path, e))?;
        let relative = dir.join(entry.file_name());
        let node = if kind.is_dir() {
            Node::Folder(read_folder(world, &relative, skipped)?)
        } else if kind.is_file() {
            check_writable(&path)?;
            Node::Old(relative)
        } else {
            return Err(UpgradeError::Link(path));
        };
        folder.insert(entry.file_name(), node);
    }
    Ok(folder)
}

/// A file this process may not write stops the upgrade before it begins, like in the game. One
/// held for a moment by another program does not.
fn check_writable(path: &Path) -> Result<(), Error> {
    match std::fs::OpenOptions::new().write(true).open(path) {
        Err(e) if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) => {
            Err(Error::io(path, e))
        }
        _ => Ok(()),
    }
}

/// The same for a folder, tried with a throwaway file: the standard library cannot ask.
fn check_folder_writable(folder: &Path) -> Result<(), Error> {
    let test = folder.join(WRITE_TEST);
    std::fs::File::create(&test).map_err(|e| Error::io(folder, e))?;
    step();
    std::fs::remove_file(&test).map_err(|e| Error::io(&test, e))
}

/// Two names that differ only by their case are the same place on some file systems: a second file
/// written anew stops the upgrade. Files left as they are ([`Node::Old`]) are only listed here, not
/// compared.
fn lay_out(folder: Folder, at: &Path, new_world: &Path, moves: &mut Vec<Move>) -> Result<(), UpgradeError> {
    for (name, node) in folder {
        let to = at.join(name);
        let real = new_world.join(&to);
        match node {
            Node::Folder(inner) => {
                create_dir(&real)?;
                lay_out(inner, &to, new_world, moves)?;
            }
            Node::Copy(copy) => {
                if real.exists() {
                    return Err(taken(&real));
                }
                std::fs::rename(&copy, &real).map_err(|e| Error::io(&copy, e))?;
                step();
            }
            Node::Old(from) => moves.push(Move { from, to }),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world holding these files, each with its own path as text, and its tree.
    fn tree(tag: &str, files: &[&str]) -> (PathBuf, Tree) {
        let dir = std::env::temp_dir().join(format!("rc-upgrade-tree-{tag}-{}", std::process::id()));
        let world = rc_testdata::scratch(dir);
        for file in files {
            let path = world.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
        let work = world.join("filefix");
        std::fs::create_dir_all(&work).unwrap();
        let tree = Tree::of_world(&world, &work).unwrap();
        (world, tree)
    }

    fn text(tree: &Tree, path: &str) -> Option<String> {
        tree.read(path).unwrap().map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn moves_like_the_games() {
        let (world, mut tree) = tree("moves", &["a/x", "a/sub/y", "b", "c/z"]);
        assert_eq!(tree.names(""), ["a", "b", "c"]);
        assert_eq!(tree.folders(""), ["a", "c"]);
        tree.rename("missing", "b").unwrap();
        tree.rename("a", "new/place/a").unwrap();
        assert_eq!(text(&tree, "new/place/a/sub/y").as_deref(), Some("a/sub/y"));
        assert!(!tree.exists("a") && !tree.exists("A") && tree.exists("b"));
        // Never merged nor replaced, and nothing goes under a file.
        assert!(matches!(tree.rename("c", "new"), Err(UpgradeError::TargetExists(p)) if p == "new"));
        assert!(matches!(tree.rename("c", "b/c"), Err(UpgradeError::TargetExists(p)) if p == "b"));
        assert!(matches!(tree.rename("b", "new/place/a/x/b/c"), Err(UpgradeError::Aborted(_))));
        // The world itself has not moved.
        assert!(world.join("a/sub/y").exists() && !world.join("new").exists());
    }

    #[test]
    fn names_that_match_move_within_their_folder() {
        let (_, mut tree) = tree("matching", &["data/map_0.dat", "data/map_12.dat", "data/map_x.dat"]);
        let new_name = |name: &str| {
            let digits = name.strip_prefix("map_")?.strip_suffix(".dat")?;
            digits.bytes().all(|b| b.is_ascii_digit()).then(|| format!("minecraft/maps/{digits}.dat"))
        };
        tree.rename_matching("data", new_name).unwrap();
        tree.rename_matching("nowhere", new_name).unwrap();
        assert_eq!(tree.names("data"), ["map_x.dat", "minecraft"]);
        assert_eq!(tree.names("data/minecraft/maps"), ["0.dat", "12.dat"]);
    }

    #[test]
    fn only_empty_folders_are_deleted() {
        let (world, mut tree) = tree("delete", &["full/x", "mac/.DS_Store", "both/.DS_Store", "both/x", "file"]);
        for path in ["full", "mac", "both", "file", "missing"] {
            tree.delete(path);
        }
        assert_eq!(tree.names(""), ["both", "full"]);
        tree.delete("full/x");
        tree.delete("full");
        assert_eq!(tree.names(""), ["both"]);
        assert!(world.join("full/x").exists() && world.join("file").exists());
    }

    #[test]
    fn written_files_are_copies() {
        let (world, mut tree) = tree("write", &["kept", "changed", "folder/x"]);
        tree.write("changed", b"new").unwrap();
        tree.write("some/where/else", b"added").unwrap();
        assert_eq!(text(&tree, "changed").as_deref(), Some("new"));
        assert_eq!(text(&tree, "missing"), None);
        assert_eq!(text(&tree, "kept/under/a/file"), None);
        assert!(tree.read("folder").is_err());
        // Neither in the place of a folder nor under a file.
        assert!(tree.write("folder", b"new").is_err() && tree.write("kept/under", b"new").is_err());
        assert_eq!(text(&tree, "folder/x").as_deref(), Some("folder/x"));
        assert_eq!(std::fs::read_to_string(world.join("changed")).unwrap(), "changed");
        // Moved afterwards, a copy is still one.
        tree.rename("changed", "moved").unwrap();
        let new_world = world.join("filefix/new_world");
        let mut moves = tree.lay_out(&new_world).unwrap();
        moves.sort_by(|a, b| a.from.cmp(&b.from));
        let expected = [("folder", "x"), ("", "kept")].map(|(folder, name)| Path::new(folder).join(name));
        assert_eq!(moves, expected.map(|path| Move { from: path.clone(), to: path }));
        assert_eq!(std::fs::read_to_string(new_world.join("moved")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(new_world.join("some/where/else")).unwrap(), "added");
        assert!(new_world.join("folder").is_dir() && !new_world.join("kept").exists());
        assert!(!world.join("filefix/cow").exists());
    }

    #[cfg(windows)]
    #[test]
    fn names_that_differ_by_their_case_stop_the_upgrade() {
        for (tag, first, second) in [("case-dir", "Data/x", "data/y"), ("case-file", "X", "x")] {
            let (world, mut tree) = tree(tag, &[]);
            tree.write(first, b"first").unwrap();
            tree.write(second, b"second").unwrap();
            let laid_out = tree.lay_out(&world.join("filefix/new_world"));
            assert!(matches!(laid_out, Err(UpgradeError::TargetExists(_))), "{laid_out:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_written_stops_the_upgrade() {
        use std::os::unix::fs::PermissionsExt;
        let (world, _) = tree("read-only", &["folder/x"]);
        let folder = world.join("folder");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Nothing stops the administrator, here or in the game.
        let allowed = std::fs::write(folder.join("try"), "").is_ok();
        std::fs::remove_dir_all(world.join("filefix/cow")).unwrap();
        let read = Tree::of_world(&world, &world.join("filefix"));
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(matches!(read, Err(UpgradeError::Aborted(_))), !allowed);
    }

    /// Bytes that do not compress: beyond 1 MiB, a chunk goes to a file of its own.
    fn noise(len: usize) -> Vec<u8> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        };
        (0..len).map(|_| next()).collect()
    }

    #[test]
    fn regions_change_with_their_big_chunks() {
        let (world, _) = tree("region", &["region/note", "region/c.40.0.mcc"]);
        let folder = world.join("region");
        let big = noise(1 << 21);
        let mut region = RegionFile::open_or_create(&folder.join("r.0.0.mca")).unwrap();
        region.write(1, 1, 0, &big).unwrap();
        region.write(3, 3, 0, &big).unwrap();
        region.close().unwrap();

        std::fs::remove_dir_all(world.join("filefix/cow")).unwrap();
        let mut tree = Tree::of_world(&world, &world.join("filefix")).unwrap();
        assert!(!tree.edit_region("region", (1, 0), |_| panic!("no such region")).unwrap());
        assert!(!tree.edit_region("nowhere", (0, 0), |_| panic!("no such folder")).unwrap());
        let edited = tree.edit_region("region", (0, 0), |region| {
            assert!(region.read(1, 1, 0).is_ok_and(|chunk| chunk.as_deref() == Some(&big[..])));
            region.write(1, 1, 0, b"small").unwrap();
            region.write(2, 2, 0, &big).unwrap();
            Ok(())
        });
        assert!(edited.unwrap());
        assert_eq!(tree.names("region"), ["c.2.0.mcc", "c.3.0.mcc", "c.40.0.mcc", "note", "r.0.0.mca"]);
        assert!(folder.join("c.1.0.mcc").exists() && !folder.join("c.2.0.mcc").exists());

        let new_world = world.join("filefix/new_world");
        let moves = tree.lay_out(&new_world).unwrap();
        assert_eq!(moves.len(), 2, "{moves:?}");
        let mut region = RegionFile::open(&new_world.join("region/r.0.0.mca"), false).unwrap();
        let mut chunk = |i: usize| region.read(i, i as i32, 0).ok().flatten();
        assert_eq!(chunk(1).as_deref(), Some(&b"small"[..]));
        assert!(chunk(2).as_deref() == Some(&big[..]) && chunk(3).as_deref() == Some(&big[..]));
    }
}
