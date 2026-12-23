//! F3+F6 over the screens of the worlds.

use super::*;

/// The alerts and the warning about a symbolic link give way, like every screen Escape closes by
/// itself; the questions, which take Escape for an answer, and the waits do not.
#[test]
fn f3_options_replace_the_alerts_not_the_questions() {
    let lang = rc_text::Lang::default();
    let gives_way = |screen: Scr| {
        let mut s = Solo::empty(Arc::new(VersionData::default()));
        s.stack.push(screen);
        s.gives_way()
    };
    assert!(gives_way(recreate_error(&lang)), "alert");
    assert!(gives_way(symlink_notice(&lang)), "symbolic link, from the list");
    assert!(gives_way(symlink_refused(&lang)), "symbolic link, on opening");
    let text = || Component::text("?");
    let question =
        confirm(&lang, text(), text(), ("gui.proceed", ConfirmAction::Title), ("gui.cancel", ConfirmAction::Pop));
    assert!(!gives_way(question), "question");
    assert!(!gives_way(Scr::Message(Box::new(Message::new("menu.savingLevel", None)))), "wait");
}
