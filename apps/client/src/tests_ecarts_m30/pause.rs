//! Which screen is on top, and when the game takes the mouse back.

use super::*;

fn dialog(pauses: bool) -> Shown {
    Shown { dialog: Some(pauses), ..Default::default() }
}

/// A server sends a dialog on arrival, while the world loads: at the end of the loading the mouse stays
/// free for it. Before, only the chat was looked at and the dialog could not be clicked. The same answer
/// serves "Back to Game", the end of the advancements and of the packs prompt.
#[test]
fn the_mouse_goes_back_to_the_game_only_without_a_screen() {
    assert!(only_the_world(true, Shown::default()));
    assert!(!only_the_world(false, Shown::default()), "loading screen or no world");
    let open = [
        dialog(false),
        Shown { confirm: true, ..Default::default() },
        Shown { prompt: true, ..Default::default() },
        Shown { full: true, ..Default::default() },
        Shown { menu: Some(false), ..Default::default() },
        Shown { win: Some(true), ..Default::default() },
        Shown { death: true, ..Default::default() },
        Shown { overlay: Some(Top::Sign), ..Default::default() },
        Shown { container: true, ..Default::default() },
        Shown { chat: true, ..Default::default() },
    ];
    for s in open {
        let top = top_of(&s);
        assert!(!only_the_world(true, s), "{top:?}");
    }
    // The loading of resources covers the screens without being one.
    assert!(only_the_world(true, Shown { reload: true, ..Default::default() }));
    assert!(!only_the_world(true, Shown { reload: true, ..dialog(false) }));
}

/// The dialog takes the place of the advancements, statistics, packs and F3 options screens; before,
/// they stayed on top (and paused the game) while the dialog got the input. Only a confirmation or the
/// packs prompt cover it.
#[test]
fn a_dialog_covers_the_full_screens() {
    let full = || Shown { full: true, win: Some(false), ..dialog(false) };
    assert_eq!(top_of(&full()), Top::Dialog { pauses: false });
    assert_eq!(top_of(&Shown { dialog: None, ..full() }), Top::Full);
    assert_eq!(top_of(&Shown { confirm: true, ..full() }), Top::Full);
    assert_eq!(top_of(&Shown { prompt: true, ..full() }), Top::Full);
}
