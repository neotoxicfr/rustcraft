//! The list of files to move, kept on the disk so that an exchange cut by a crash or a power loss
//! is finished at the next opening. Same file and same format as the game: each finishes what the
//! other left.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::UpgradeError;
use crate::Error;

/// An unchanged file: its path in the old world, its path in the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Writes the list, forced to the disk before the first file moves. It appears under its name
/// complete or not at all: a list cut short would block the world for ever, as it does in the game.
pub(super) fn write(list: &Path, moves: &[Move]) -> Result<(), Error> {
    let entries: Option<Vec<Value>> =
        moves.iter().map(|m| Some(json!({ "from": text(&m.from)?, "to": text(&m.to)? }))).collect();
    let entries = entries.ok_or_else(|| Error::Format("the world has a file whose name is not text".into()))?;
    let json = serde_json::to_vec_pretty(&json!({ "moves": entries })).map_err(|e| Error::Format(e.to_string()))?;
    crate::save::replace(list, &json, false).map_err(|e| Error::io(list, e))?;
    // The name itself too, where the system allows it (not on Windows): without the list, the next
    // opening would take the files already moved for leftovers.
    if let Some(folder) = list.parent() {
        let _ = std::fs::File::open(folder).and_then(|f| f.sync_all());
    }
    Ok(())
}

/// Reads the list back. One that does not read is left where it is, like everything beside it.
pub(super) fn read(list: &Path) -> Result<Vec<Move>, UpgradeError> {
    let json = std::fs::read_to_string(list).map_err(|e| Error::io(list, e))?;
    let entries = serde_json::from_str::<Value>(&json).ok().as_ref().and_then(moves);
    entries.ok_or_else(|| UpgradeError::Unexpected(format!("{}: not a list of moves", list.display())))
}

fn moves(json: &Value) -> Option<Vec<Move>> {
    let path = |entry: &Value, key: &str| guarded(entry.get(key)?.as_str()?);
    let entries = json.get("moves")?.as_array()?;
    entries.iter().map(|e| Some(Move { from: path(e, "from")?, to: path(e, "to")? })).collect()
}

/// A path relative to one of the two folders, with `/` separators whatever the system.
fn text(path: &Path) -> Option<String> {
    let names: Option<Vec<&str>> = path.iter().map(OsStr::to_str).collect();
    names.map(|n| n.join("/"))
}

/// The path of an entry, refused (like the game) when it is empty or leaves its folder.
fn guarded(text: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in Path::new(text).components() {
        match part {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir if path.pop() => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rc-upgrade-list-{tag}-{}", std::process::id()));
        let dir = rc_testdata::scratch(dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("upgrade_in_progress.json")
    }

    fn moved(from: &str, to: &str) -> Move {
        Move { from: from.into(), to: to.into() }
    }

    #[test]
    fn written_like_the_games_and_read_back() {
        let list = list("round");
        let moves = [
            moved("region/r.0.0.mca", "dimensions/minecraft/overworld/region/r.0.0.mca"),
            moved("icon.png", "icon.png"),
        ];
        write(&list, &moves).unwrap();
        let json: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
        assert_eq!(
            json,
            json!({ "moves": [
                { "from": "region/r.0.0.mca", "to": "dimensions/minecraft/overworld/region/r.0.0.mca" },
                { "from": "icon.png", "to": "icon.png" },
            ] })
        );
        assert_eq!(read(&list).unwrap(), moves);
        // Nothing else left beside it.
        assert_eq!(std::fs::read_dir(list.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn a_list_that_does_not_read_is_refused_and_kept() {
        let list = list("bad");
        let mut cases = vec!["".to_owned(), "{ \"moves\": [ { \"fr".into(), "{}".into(), "{ \"moves\": {} }".into()];
        cases.push(json!({ "moves": [{ "from": "a" }] }).to_string());
        for path in ["", ".", "a/..", "../a", "a/../../b", "/a"] {
            cases.push(json!({ "moves": [{ "from": path, "to": "a" }] }).to_string());
            cases.push(json!({ "moves": [{ "from": "a", "to": path }] }).to_string());
        }
        for case in cases {
            std::fs::write(&list, &case).unwrap();
            assert!(matches!(read(&list), Err(UpgradeError::Unexpected(_))), "{case}");
            assert_eq!(std::fs::read_to_string(&list).unwrap(), case);
        }
        // Bytes that are not text: a read error, like in the game.
        std::fs::write(&list, b"{ \"moves\": [] }\xff").unwrap();
        assert!(matches!(read(&list), Err(UpgradeError::Aborted(_))));
    }

    #[test]
    fn paths_are_simplified_like_the_games() {
        assert_eq!(guarded("./a//b/../c"), Some(Path::new("a").join("c")));
    }
}
