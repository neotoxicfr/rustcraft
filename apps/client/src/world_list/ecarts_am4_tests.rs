//! Worlds of older versions: what the list says of them, and the way from "Play" to the world, the
//! upgrade of their files included.

use rc_sim::lock::SessionLock;
use rc_sim::world_upgrade::{Progress, UpgradeError, Work};
use rc_text::{Arg, Content};

use super::tests::{OLDEST, REFUSE_THREADS, list, settle, solo, summary, tmp, write_settings};
use super::upgrade::{Counts, Outcome, Shown, Upgrade, cancel_button};
use super::*;

const NOW: i32 = rc_sim::chunk::DATA_VERSION;
/// Before the last move of files.
const BEFORE: i32 = 4898;

fn lang() -> rc_text::Lang {
    rc_text::Lang::default()
}

fn compound(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.into())
}

fn write(file: &Path, data: Vec<(&str, Nbt)>) {
    let root = compound(vec![("Data", compound(data))]);
    std::fs::write(file, rc_sim::nbtio::gzip(&rc_sim::nbtio::encode_root(&root))).expect("level.dat");
}

/// `level.dat` of a world whose data and last player are of `version`.
pub(super) fn write_level(dir: &Path, version: i32) {
    let played = compound(vec![("Name", text("then")), ("Id", Nbt::Int(version))]);
    let data = vec![("version", Nbt::Int(19133)), ("DataVersion", Nbt::Int(version)), ("Version", played)];
    write(&dir.join("level.dat"), data);
}

/// The files a world of `version` needs to open.
pub(crate) fn write_world(dir: &Path, version: i32) {
    write_level(dir, version);
    write_settings(dir, &[]);
}

/// A world of `version` that opens, and the stack over the list that shows it.
fn world(name: &str, version: i32) -> (PathBuf, Solo) {
    let dir = tmp(&format!("am4-{name}"));
    write_world(&dir, version);
    let mut s = solo();
    s.stack.push(list(vec![Summary::read(&dir)]));
    (dir, s)
}

fn key(c: &Component) -> &str {
    match &c.content {
        Content::Translate { key, .. } => key,
        Content::Text(text) => text,
        _ => "",
    }
}

/// Text keys of the screen on top: title, message, buttons.
fn said(s: &Solo) -> (String, String, Vec<String>) {
    let Some(Scr::Ask(c, _) | Scr::Alert(c, _)) = s.stack.last() else { panic!("a question or an alert") };
    let buttons = c.buttons().iter().map(|b| b.1.clone()).collect();
    (key(&c.title).to_owned(), key(&c.message).to_owned(), buttons)
}

fn escape() -> In<'static> {
    In::Key(KeyCode::Escape, ModifiersState::empty())
}

/// What the button `rank` of the screen on top leads to.
fn press(s: &mut Solo, rank: usize) -> Vec<Out> {
    let then = match s.stack.last() {
        Some(Scr::Ask(c, answers)) => {
            let id = c.buttons()[rank].0;
            answers.iter().find(|(i, _)| *i == id).expect("an answer").1.clone()
        }
        Some(Scr::Alert(_, then)) if rank == 0 => then.clone(),
        _ => panic!("a question or an alert"),
    };
    s.apply(&lang(), action_msgs(then))
}

/// The background work of the upgrade finished, then a tick.
fn upgraded(s: &mut Solo) -> Vec<Out> {
    while matches!(s.stack.last(), Some(Scr::Upgrade(u)) if u.working()) {
        std::thread::yield_now();
    }
    settle(s)
}

fn is_list(s: &Solo) -> bool {
    matches!(s.stack[..], [Scr::List(_)])
}

/// What the list says of a world by the fields of its `level.dat`, like the game.
#[test]
fn a_summary_says_what_the_game_says() {
    let dir = tmp("am4-summary");
    let read = |data: Vec<(&str, Nbt)>| {
        write(&dir.join("level.dat"), data);
        Summary::read(&dir)
    };
    let format = |v: i32| ("version", Nbt::Int(v));
    let data = |v: i32| ("DataVersion", Nbt::Int(v));
    let version = |fields: Vec<(&str, Nbt)>| ("Version", compound(fields));

    // From before 1.9: nothing says which version played it.
    let old = read(vec![format(19133), ("GameType", Nbt::Int(1)), ("hardcore", Nbt::Byte(1))]);
    assert_eq!((old.data_version, old.played_version, old.version_name.as_deref()), (-1, 0, None));
    assert_eq!((old.last_played, old.copy_offer()), (0, Some(CopyOffer::FileFixing)));
    assert!(old.commands && old.hardcore && !old.corrupted && old.requires_file_fixing());
    assert!(!old.can_play() && !old.can_edit(), "not converted yet");

    // The data say whether the files move, the version that last played it whether a copy is offered.
    let id = |v: i32| version(vec![("Name", text("x")), ("Id", Nbt::Int(v))]);
    let moved = read(vec![format(19133), data(BEFORE), id(NOW)]);
    assert!(moved.requires_file_fixing() && moved.copy_offer().is_none());
    let offered = read(vec![format(19133), data(NOW), id(BEFORE)]);
    assert!(!offered.requires_file_fixing() && offered.can_edit());
    assert_eq!(offered.copy_offer(), Some(CopyOffer::FileFixing));
    let italics = |w: &Summary| w.info(&lang()).iter().filter(|c| c.style.italic).map(|c| c.c).collect::<String>();
    assert_eq!((italics(&moved).as_str(), italics(&offered).as_str()), ("", "x"));
    assert!(read(vec![format(19133), data(NOW), id(NOW + 1)]).downgrade());

    // What is missing in `Version` is what this version would write; an empty name is unknown.
    let bare = read(vec![format(19133), data(NOW), version(vec![])]);
    assert_eq!((bare.played_version, bare.version_name.as_deref()), (NOW, Some(crate::front::VERSION_NAME)));
    let nameless = read(vec![format(19133), data(NOW), version(vec![("Name", text(""))])]);
    assert_eq!(nameless.version_name, None);
    let modes = [(-1, 0), (0, 0), (2, 2), (3, 3), (4, 0)];
    for (mode, shown) in modes {
        assert_eq!(read(vec![format(19133), data(NOW), ("GameType", Nbt::Int(mode))]).game_mode, shown);
    }

    // An unknown format is unreadable; the one from before 1.2 is listed, but can only be deleted.
    assert!(read(vec![data(NOW)]).corrupted && read(vec![format(1), data(NOW)]).corrupted);
    let before = read(vec![format(19132), data(NOW), id(NOW)]);
    assert!(before.before_anvil && !before.corrupted && !before.can_play() && !before.can_edit());
    let info: String = before.info(&lang()).iter().map(|c| c.c).collect();
    assert_eq!(info, "selectWorld.conversion");
    assert!(SelectWorld::join(&lang(), &before).is_empty(), "neither by a click");
}

/// From "Upgrade and Play" to the world: copy offered, files moved in the background, then "join
/// now?". The world stays locked until the answer; "No" and Escape go back to the list.
#[test]
fn an_old_world_is_upgraded_then_entered() {
    OLDEST.set(Some(0));
    for entered in [true, false] {
        let (dir, mut s) = world("upgraded", BEFORE);
        s.upgrade = |dir, lock, _| {
            write_level(dir, NOW);
            Ok(lock)
        };
        let w = Summary::read(&dir);
        assert!(w.can_play() && !w.can_edit());
        let _ = s.apply(&lang(), SelectWorld::join(&lang(), &w));
        let Some(Scr::Backup(b)) = s.stack.last() else { panic!("a copy offered first") };
        assert_eq!(b.title, chars("selectWorld.backupQuestion.file_fixing_required"), "not in red");
        assert_eq!(key(&b.message), "selectWorld.backupWarning.file_fixing_required");
        let next = b.next.expect("opening");
        let _ = s.apply(&lang(), vec![Msg::Close, Msg::Open(dir.clone(), next)]);
        assert!(matches!(s.stack.last(), Some(Scr::Upgrade(_))));
        assert!(!s.gives_way() && upgraded(&mut s).is_empty());
        assert_eq!(said(&s), ("upgradeWorld.done".into(), "upgradeWorld.joinNow".into(), vec!["gui.yes".into(), "gui.no".into()]));
        assert!(SessionLock::is_locked(&dir), "kept during the question");
        let _ = press(&mut s, usize::from(!entered));
        assert!(!SessionLock::is_locked(&dir));
        let out = settle(&mut s);
        if entered {
            assert!(matches!(out.as_slice(), [Out::Open(d, Opening::Normal)] if *d == dir));
        } else {
            assert!(!out.iter().any(|o| matches!(o, Out::Open(..))));
        }
    }
    OLDEST.set(None);
}

/// A world whose files are in place goes straight to its data packs, without the progress screen.
#[test]
fn a_current_world_is_not_upgraded() {
    let (dir, mut s) = world("current", NOW);
    s.upgrade = |_, _, _| panic!("nothing to upgrade");
    let _ = s.apply(&lang(), SelectWorld::join(&lang(), &Summary::read(&dir)));
    let out = settle(&mut s);
    assert!(matches!(out.as_slice(), [Out::Open(d, Opening::Normal)] if *d == dir));
}

/// Each way an upgrade can end badly has its screen, from which the list comes back.
#[test]
fn what_stops_an_upgrade_is_told() {
    fn io() -> rc_sim::Error {
        rc_sim::Error::Refused("no".into())
    }
    let aborted = |message: &str| {
        let buttons = vec!["gui.back".to_owned(), "upgradeWorld.aborted.reportBug".into()];
        ("upgradeWorld.aborted.title".to_owned(), message.to_owned(), buttons)
    };
    let alert = |name: &str, button: &str| {
        (format!("upgradeWorld.{name}.title"), format!("upgradeWorld.{name}.message"), vec![button.to_owned()])
    };
    let cases: [(Upgrade, _); 6] = [
        (|_, _, _| Err(UpgradeError::Canceled), alert("canceled", "gui.ok")),
        (|dir, _, _| Err(UpgradeError::Link(dir.into())), alert("symlink", "gui.back")),
        (|_, _, _| Err(UpgradeError::TargetExists("a".into())), aborted("upgradeWorld.aborted.file_already_exists")),
        (|_, _, _| Err(io().into()), aborted("upgradeWorld.aborted.message")),
        (|_, _, _| panic!("a bug"), aborted("upgradeWorld.aborted.message")),
        (
            |_, _, _| Err(UpgradeError::FailedCleanup { new_world: "w upgraded".into(), cause: io() }),
            alert("failed_cleanup", "gui.back"),
        ),
    ];
    for (upgrade, expected) in cases {
        let (dir, mut s) = world("stopped", BEFORE);
        s.upgrade = upgrade;
        let _ = s.apply(&lang(), vec![Msg::Open(dir.clone(), Stage::Upgrade)]);
        assert!(upgraded(&mut s).is_empty());
        assert_eq!(said(&s), expected);
        assert!(!SessionLock::is_locked(&dir), "{expected:?}");
        if let Some(Scr::Alert(c, _)) = s.stack.last()
            && let Content::Translate { with, .. } = &c.message.content
            && let [Arg::Component(name)] = &with[..]
        {
            assert_eq!((key(name), name.style.color), ("w upgraded", Some(0x80_8080)));
        } else {
            assert_ne!(expected.0, "upgradeWorld.failed_cleanup.title", "the new folder is named");
        }
        let _ = press(&mut s, 0);
        assert!(!s.stack.iter().any(|x| matches!(x, Scr::Ask(..) | Scr::Alert(..) | Scr::Upgrade(_))));
    }
}

/// "Report a Bug" asks before the address is opened, like the game; the answer goes back to the
/// failure, whose Escape is "Back". The same question is asked by the recovery screen.
#[test]
fn a_bug_is_reported_after_a_question() {
    let (dir, mut s) = world("report", BEFORE);
    s.upgrade = |_, _, _| Err(UpgradeError::TargetExists("a".into()));
    let _ = s.apply(&lang(), vec![Msg::Open(dir, Stage::Upgrade)]);
    let _ = upgraded(&mut s);
    let failure = said(&s);
    for answer in 0..3 {
        let _ = press(&mut s, 1);
        let (title, address, buttons) = said(&s);
        assert_eq!((title.as_str(), address.as_str()), ("chat.link.confirmTrusted", BUGS_URL));
        assert_eq!(buttons, ["chat.link.open", "chat.copy", "gui.cancel"]);
        let _ = press(&mut s, answer);
        assert_eq!(said(&s), failure);
        let opened = crate::links::tests::take_opened();
        assert_eq!(opened.len(), usize::from(answer == 0), "{opened:?}");
    }
    let Some(Scr::Ask(c, answers)) = s.stack.last_mut() else { panic!("the failure") };
    let (_, escaped) = feed(&mut c.panel, &escape());
    assert!(escaped && matches!(answers.last(), Some((_, ConfirmAction::ToList))));
}

/// "Cancel" is asked for once and the screen waits for the upgrade to stop; leaving the screen in
/// another way (window closed) waits too, so that no file is left halfway.
#[test]
fn a_canceled_upgrade_is_waited_for() {
    fn until_canceled(_: &Path, lock: SessionLock, progress: &Progress) -> Outcome {
        while !progress.is_canceled() {
            std::thread::yield_now();
        }
        lock.release();
        Err(UpgradeError::Canceled)
    }
    let (dir, mut s) = world("canceled", BEFORE);
    s.upgrade = until_canceled;
    let _ = s.apply(&lang(), vec![Msg::Open(dir.clone(), Stage::Upgrade)]);
    assert!(s.tick(&lang()).is_empty() && SessionLock::is_locked(&dir));
    let Some(Scr::Upgrade(u)) = s.stack.last_mut() else { panic!("progress screen") };
    u.panel = cancel_button((427, 240), "Cancel", false);
    let button = |u: &Upgrading| u.panel.widgets.iter().map(|w| (w.x, w.y, w.w, w.active)).collect::<Vec<_>>();
    assert_eq!(button(u), [(113, 220, 200, true)]);
    let (events, _) = feed(&mut u.panel, &escape());
    u.answer(&events);
    assert!(u.working() && button(u)[0].3, "Escape does nothing");
    u.answer(&[Event::Press(1)]);
    assert!(!button(u)[0].3);
    let _ = upgraded(&mut s);
    assert_eq!(said(&s).0, "upgradeWorld.canceled.title");

    let _ = s.apply(&lang(), vec![Msg::Close, Msg::Open(dir.clone(), Stage::Upgrade)]);
    drop(s);
    assert!(!SessionLock::is_locked(&dir), "stopped before the screen is gone");
}

/// No thread for the upgrade: said at once instead of a progress that never moves.
#[test]
fn an_upgrade_without_a_thread_is_aborted() {
    let (dir, mut s) = world("no-thread", BEFORE);
    REFUSE_THREADS.set(true);
    let _ = s.apply(&lang(), vec![Msg::Open(dir.clone(), Stage::Upgrade)]);
    REFUSE_THREADS.set(false);
    assert_eq!(said(&s).0, "upgradeWorld.aborted.title");
    assert!(!SessionLock::is_locked(&dir));
}

/// The progress as the game lays it out, below its title.
#[test]
fn lines_of_the_progress() {
    let mut counts =
        Counts { stages: (0, 0), operations: (0, 0), work_operations: (0, 0), work: Work::Files };
    let text = |s: &str| Shown::Text(s.into());
    assert_eq!(counts.shown(&lang()), [(12, text("upgradeWorld.info.scanning"))]);
    counts.operations = (45, 137);
    counts.stages = (3, 8);
    counts.work_operations = (8, 100);
    counts.work = Work::LegacyStructures;
    let lines = [
        (12, Shown::Bar(75)),
        (19, text("upgradeWorld.info.converted")),
        (31, text("upgradeWorld.info.total")),
        (43, text("upgradeWorld.info.file_fix_stage")),
        (77, text("upgradeWorld.progress.type.legacy_structures")),
        (89, Shown::Bar(16)),
        (96, text("upgradeWorld.progress.percentage")),
    ];
    assert_eq!(counts.shown(&lang()), lines);
    // Nothing counted in this part yet, then more done than announced.
    for (work, bar) in [((0, 0), 0), ((3, 2), 200)] {
        counts.work_operations = work;
        assert_eq!(counts.shown(&lang())[5], (89, Shown::Bar(bar)));
    }
}

/// Opened without the list, a world is looked at the same way: the quick launch went straight to the
/// data packs, whatever the version.
#[test]
fn a_quick_launch_asks_the_same_questions() {
    let open = |dir: &Path| Solo::opening(&lang(), Arc::new(VersionData::default()), dir.to_owned()).0;
    let dir = tmp("am4-direct");
    write_level(&dir, NOW + 1);
    let s = open(&dir);
    assert!(matches!(s.stack.last(), Some(Scr::Backup(b)) if b.next == Some(Stage::Upgrade)));
    write(&dir.join("level.dat"), vec![("version", Nbt::Int(19132)), ("DataVersion", Nbt::Int(NOW))]);
    assert_eq!(said(&open(&dir)).0, "selectWorld.conversion");
    let april = compound(vec![("Name", text("joke")), ("Id", Nbt::Int(NOW)), ("Series", text("april"))]);
    let data = vec![("version", Nbt::Int(19133)), ("DataVersion", Nbt::Int(NOW)), ("Version", april)];
    write(&dir.join("level.dat"), data);
    let mut s = open(&dir);
    assert_eq!(said(&s).0, "selectWorld.incompatible.title");
    assert!(matches!(press(&mut s, 0)[..], [Out::Back]), "no list below: the title screen");
    std::fs::write(dir.join("level.dat"), b"not nbt").expect("level.dat");
    assert!(matches!(open(&dir).stack.last(), Some(Scr::Recover(r)) if !r.can));

    // Too old for us: refused by the upgrade itself, the world left as it was.
    write_level(&dir, 100);
    let level = std::fs::read(dir.join("level.dat")).expect("level.dat");
    if rc_datafix::OLDEST_CONVERTIBLE > 100 {
        let mut s = open(&dir);
        let _ = s.apply(&lang(), vec![Msg::Close, Msg::Open(dir.clone(), Stage::Upgrade)]);
        let _ = upgraded(&mut s);
        let (title, message, _) = said(&s);
        assert!(title == "upgradeWorld.aborted.title" && message.contains("Rustcraft"));
        assert_eq!(std::fs::read(dir.join("level.dat")).expect("level.dat"), level);
    }
}

/// A restored `level.dat` is that of an older world perhaps: "Continue" looks at it from the start.
/// The old code went straight to the data packs. A copy of an unknown format restores nothing.
#[test]
fn a_restored_world_is_looked_at_again() {
    let dir = tmp("am4-restored");
    write_level(&dir, NOW + 1);
    std::fs::rename(dir.join("level.dat"), dir.join("level.dat_old")).expect("copy");
    std::fs::write(dir.join("level.dat"), b"not nbt").expect("level.dat");
    let mut s = solo();
    s.stack.push(list(vec![Summary::read(&dir)]));
    let _ = s.apply(&lang(), vec![Msg::Restore(dir.clone(), Some(SessionLock::take(&dir).expect("lock")))]);
    let _ = press(&mut s, 0);
    assert!(matches!(s.stack.last(), Some(Scr::Backup(_))), "a copy offered, for its version");

    write(&dir.join("level.dat_old"), vec![("LevelName", text("no format"))]);
    std::fs::write(dir.join("level.dat"), b"not nbt").expect("level.dat");
    let mut recovery = Recover::new(&dir, SessionLock::take(&dir).expect("lock"));
    assert!(!recovery.can);
    let reported = recovery.answer(vec![Event::Press(R_BUGS)], false);
    assert!(matches!(reported[..], [Msg::AskLink(BUGS_URL)]) && crate::links::tests::take_opened().is_empty());
}

/// The demo world is not created again, empty, when the upgrade of the player's was cut: its new
/// folder is named.
#[test]
fn no_demo_world_over_a_cut_upgrade() {
    let dir = tmp("am4-demo").join("Demo_World");
    let upgraded = dir.with_file_name("Demo_World upgraded");
    std::fs::create_dir_all(&upgraded).expect("folder");
    write_level(&upgraded, NOW);
    let mut s = Solo::creating_demo(&lang(), Arc::new(VersionData::default()), dir.clone());
    assert_eq!(said(&s).0, "upgradeWorld.failed_cleanup.title");
    assert!(s.running.is_none() && !dir.exists());
    assert!(matches!(press(&mut s, 0)[..], [Out::Back]));
}

/// The questions have the game's spacing: 8 between the lines, the buttons 16 lower still.
#[test]
fn rows_of_a_question() {
    let question = confirm(
        &lang(),
        Component::text("title"),
        Component::text("message"),
        ("gui.yes", ConfirmAction::Pop),
        ("gui.no", ConfirmAction::Pop),
    );
    let Scr::Ask(c, _) = question else { panic!("a question") };
    assert_eq!(c.question_rows(240, 1), (85, 135));
    assert_eq!(c.question_rows(240, 3), (76, 144));
}

/// A world the list shows as it was read, then gone or changed when it is opened.
#[test]
fn a_world_is_read_again_when_it_opens() {
    let (dir, mut s) = world("changed", NOW);
    let shown = Summary::read(&dir);
    std::fs::write(dir.join("level.dat"), b"not nbt").expect("level.dat");
    let _ = s.apply(&lang(), SelectWorld::join(&lang(), &shown));
    assert!(matches!(s.stack.last(), Some(Scr::Recover(_))));
    assert!(!is_list(&s) && summary(&dir).dir == dir);
}
