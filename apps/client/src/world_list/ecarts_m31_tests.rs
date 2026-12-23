//! Opening of a world whose data packs do not load, or whose folder cannot be taken; creation whose
//! folder cannot be written.

use super::tests::{is_toast, list, settle, solo, summary, tmp, write_settings};
use super::*;

fn lang() -> rc_text::Lang {
    rc_text::Lang::default()
}

/// World whose folder holds a pack; the game's data not being there, nothing can be loaded with it.
fn world_with_a_pack(name: &str) -> PathBuf {
    let dir = tmp(name);
    let pack = dir.join("datapacks").join("alpha");
    std::fs::create_dir_all(&pack).expect("folder");
    let meta = br#"{"pack":{"description":"Mine","min_format":121,"max_format":121}}"#;
    std::fs::write(pack.join("pack.mcmeta"), meta).expect("pack");
    write_settings(&dir, &[]);
    dir
}

/// Data packs that stop the loading: the game's screen, without an answer to Escape. "Back" gives the
/// list back, "Safe Mode" opens the world without the packs of its folder.
#[test]
fn packs_that_cannot_load_offer_safe_mode() {
    let dir = world_with_a_pack("m31-failure");
    let mut s = solo();
    s.stack.push(list(vec![summary(&dir)]));
    let _ = s.apply(&lang(), vec![Msg::Open(dir.clone(), Stage::Experimental)]);
    assert!(settle(&mut s).is_empty(), "not opened");
    let Some(Scr::LoadFailure(f)) = s.stack.last() else { panic!("failure screen expected") };
    let back = f.answer(&[Event::Press(2)]);
    assert!(matches!(back.as_slice(), [Msg::Out(Out::DropWorldPack), Msg::ToList]));
    assert!(f.answer(&[]).is_empty());
    let safe = f.answer(&[Event::Press(1)]);
    let _ = s.apply(&lang(), safe);
    let out = settle(&mut s);
    assert!(matches!(out.as_slice(), [Out::Open(d, Opening::SafeMode)] if *d == dir));
    // The next opening is a normal one again.
    let _ = s.apply(&lang(), vec![Msg::Open(dir.clone(), Stage::Experimental)]);
    let _ = settle(&mut s);
    assert!(matches!(s.stack.last(), Some(Scr::LoadFailure(_))));
    let failed = after_packs_read(&lang(), &dir, Err("unreadable".into()), true);
    assert!(matches!(failed, Some(Scr::Alert(_, ConfirmAction::CancelOpen))), "safe mode failed too");
}

/// Buttons of the failure screen: 150 wide, 10 apart, centred, at a sixth of the height plus 96.
#[test]
fn failure_screen_buttons() {
    let p = load_failure::buttons((427, 240), "Safe Mode", "Back", false);
    let places: Vec<_> = p.widgets.iter().map(|w| (w.x, w.y, w.w)).collect();
    assert_eq!(places, [(58, 136, 150), (218, 136, 150)]);
}

/// World taken by someone else since the list was read: the game's notification and the title screen,
/// before anything of the world is read (the opening went on to a disconnection screen).
#[test]
fn a_world_open_elsewhere_gives_the_access_failure() {
    let dir = tmp("m31-taken");
    super::ecarts_am4_tests::write_level(&dir, rc_sim::chunk::DATA_VERSION);
    let mut w = summary(&dir);
    w.data_version = rc_sim::chunk::DATA_VERSION;
    assert!(matches!(SelectWorld::join(&lang(), &w).as_slice(), [Msg::Open(..)]));
    let held = rc_sim::lock::SessionLock::take(&dir).expect("lock");
    let mut s = solo();
    s.stack.push(list(vec![summary(&dir)]));
    let out = s.apply(&lang(), SelectWorld::join(&lang(), &w));
    assert!(is_toast(&out[0], "selectWorld.access_failure"));
    assert!(s.stack.is_empty() && matches!(out[1..], [Out::Back]));
    // The same without the list (quick play).
    let direct = || Solo::opening(&lang(), Arc::new(VersionData::default()), dir.clone());
    let (s, out) = direct();
    assert!(is_toast(&out[0], "selectWorld.access_failure"));
    assert!(s.stack.is_empty() && matches!(out[1..], [Out::Back]));
    held.release();
    let (_, out) = direct();
    assert!(!out.iter().any(|o| is_toast(o, "selectWorld.access_failure")), "free again");
}

/// Creation whose folder cannot be made (a file is in the way): the game's notification, and back to
/// where the creation was opened from.
#[test]
fn a_creation_that_cannot_write_its_folder_is_left() {
    let root = tmp("m31-creation");
    std::fs::write(root.join("file"), b"in the way").expect("file");
    let mut s = solo();
    s.stack.push(list(vec![summary(Path::new("w"))]));
    let creation = crate::create_world::CreateWorld::fresh(Arc::new(VersionData::default()));
    s.stack.push(Scr::Create(Box::new(creation)));
    let packs = crate::create_world::default_packs();
    let job = Job::Create(root.join("file").join("New World"), Box::new(demo_world_settings()), Box::new(packs));
    let _ = s.apply(&lang(), vec![Msg::Job(job)]);
    let out = settle(&mut s);
    assert!(out.iter().any(|o| is_toast(o, "pack.copyFailure")));
    assert!(!s.stack.iter().any(|x| matches!(x, Scr::Create(_) | Scr::Alert(..) | Scr::Message(_))));
}
