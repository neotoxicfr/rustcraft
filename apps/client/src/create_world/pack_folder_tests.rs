//! What the pack screens read again: their folder, only once it has changed, and the launcher's asset
//! index, once per launch. The clock is given to the screens, no test waits; every change also
//! changes a name or a size, never a date alone.

use std::sync::OnceLock;
use std::time::Duration;

use super::*;
use crate::pack_stack::built_in_paths;

fn root(name: &str) -> PathBuf {
    rc_testdata::scratch(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(name))
}

fn pack(dir: &Path, name: &str, description: &str) {
    std::fs::create_dir_all(dir.join(name)).unwrap();
    let meta = format!(r#"{{"pack":{{"description":"{description}","pack_format":81}}}}"#);
    std::fs::write(dir.join(name).join("pack.mcmeta"), meta).unwrap();
}

fn screen(folder: &Path) -> (PackSelect, Instant) {
    let s = PackSelect::new(&["vanilla".into()], Some(folder.to_owned()));
    let now = Instant::now();
    (s, now)
}

fn ids(s: &PackSelect) -> Vec<&str> {
    let mut v: Vec<&str> = s.folder_packs.iter().map(|p| p.id.as_str()).collect();
    v.sort();
    v
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Data pack screen left open on a folder nobody touches: its packs are not read again (each one was
/// opened every second). The list emptied by hand tells a reading.
#[test]
fn untouched_pack_folder_is_not_read_again() {
    let folder = root("test-pack-folder-still");
    pack(&folder, "alpha", "Mine");
    let (mut s, t) = screen(&folder);
    assert_eq!(ids(&s), ["file/alpha"]);
    s.folder_packs.clear();
    for k in 1..=40 {
        s.refresh(t + ms(250 * k));
    }
    assert!(s.folder_packs.is_empty(), "read again without a change");
}

/// Packs added and removed from outside: listed one second after the last change, not in the middle of a
/// copy that goes on, like the game.
#[test]
fn pack_folder_change_is_listed_one_second_after_the_last_one() {
    let folder = root("test-pack-folder-change");
    pack(&folder, "alpha", "Mine");
    let (mut s, t) = screen(&folder);
    pack(&folder, "beta", "Mine");
    s.refresh(t + ms(300));
    std::fs::write(folder.join("gamma.zip"), b"being copied").unwrap();
    s.refresh(t + ms(900));
    s.refresh(t + ms(1850));
    assert_eq!(ids(&s), ["file/alpha"], "less than a second after the last change");
    s.refresh(t + ms(1900));
    assert_eq!(ids(&s), ["file/alpha", "file/beta"]);
    std::fs::remove_dir_all(folder.join("alpha")).unwrap();
    s.refresh(t + ms(2900));
    s.refresh(t + ms(3900));
    assert_eq!(ids(&s), ["file/beta"]);
}

/// `pack.mcmeta` edited inside a pack folder: seen by both pack screens. The resource pack screen looked
/// at the entries of its folder only, where nothing moves then.
#[test]
fn pack_folder_edited_in_place_is_seen() {
    let folder = root("test-pack-folder-edited");
    pack(&folder, "alpha", "Mine");
    let (mut s, t) = screen(&folder);
    let mut watch = FolderWatch::new(folder.clone(), t);
    pack(&folder, "alpha", "Mine, second version");
    assert!(!watch.due(t + ms(250)), "seen, not settled yet");
    assert!(watch.due(t + ms(1250)));
    assert!(!watch.due(t + ms(9000)), "once per change");
    s.refresh(t + ms(250));
    s.refresh(t + ms(1250));
    assert_eq!(s.folder_packs[0].description, "Mine, second version");
}

/// Two packs edited in place, one of them selected: only the available one takes its new description. The
/// selected one takes it once removed and the folder read again.
#[test]
fn selected_data_pack_stays_as_first_shown() {
    let folder = root("test-pack-folder-selected");
    pack(&folder, "alpha", "Mine");
    pack(&folder, "beta", "Mine");
    let (mut s, t) = screen(&folder);
    s.selected.insert(0, "file/alpha".into());
    let texts = |s: &PackSelect| {
        ["file/alpha", "file/beta"].map(|id| s.folder_pack(id).unwrap().description.as_str().unwrap().to_owned())
    };
    pack(&folder, "alpha", "Second version");
    pack(&folder, "beta", "Second version");
    s.refresh(t + ms(250));
    s.refresh(t + ms(1250));
    assert_eq!(texts(&s), ["Mine", "Second version"]);
    s.selected.remove(0);
    assert_eq!(texts(&s), ["Mine", "Second version"], "not before the next reading");
    pack(&folder, "beta", "Its third version");
    s.refresh(t + ms(1500));
    s.refresh(t + ms(2500));
    assert_eq!(texts(&s), ["Second version", "Its third version"]);
}

/// Packs the screen copied itself after a drop: listed at the next image, then not read a second time for
/// that copy.
#[test]
fn dropped_pack_is_listed_at_once() {
    let root = root("test-pack-folder-drop");
    let folder = root.join("mcworld-test");
    std::fs::create_dir_all(&folder).unwrap();
    pack(&root, "alpha", "Mine");
    let (mut s, _) = screen(&folder);
    s.copy_dropped(&[root.join("alpha")]);
    let t = Instant::now();
    s.refresh(t);
    assert_eq!(ids(&s), ["file/alpha"]);
    s.folder_packs.clear();
    for k in 1..=20 {
        s.refresh(t + ms(250 * k));
    }
    assert!(s.folder_packs.is_empty(), "read twice for one drop");
}

/// Asset index: decoded once, its packs still known when it is gone; an index not there yet is not
/// remembered as empty.
#[test]
fn asset_index_is_decoded_once() {
    let mc_dir = root("test-pack-asset-index");
    let version = mc_dir.join("26.3.json");
    let index = mc_dir.join("assets").join("indexes").join("34.json");
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    std::fs::write(&version, br#"{"assetIndex":{"id":"34"}}"#).unwrap();
    let install = rc_data::Install {
        client_jar: mc_dir.join("26.3.jar"),
        version_json: version,
        version: "26.3".into(),
        mc_dir: mc_dir.clone(),
        java: None,
    };
    let kept = OnceLock::new();
    assert!(built_in_paths(&install, Some(&kept)).is_empty());
    std::fs::write(&index, br#"{"objects":{"minecraft/resourcepacks/high_contrast.zip":{"hash":"ab12","size":1}}}"#)
        .unwrap();
    let expected = [("high_contrast".to_owned(), mc_dir.join("assets").join("objects").join("ab").join("ab12"))];
    assert_eq!(built_in_paths(&install, Some(&kept)), expected);
    std::fs::remove_file(&index).unwrap();
    assert_eq!(built_in_paths(&install, Some(&kept)), expected, "read again");
    assert!(built_in_paths(&install, None).is_empty(), "old path: read at every call");
}
