//! What the out-of-world screens no longer wait for: the account services on the title screen, the
//! next menu tick after a finished background job, the panorama under a portal's opaque
//! background. Without an installed game or without a GPU, the tests that lay screens out skip
//! themselves.

use super::*;
use crate::gui::tests_opt;

fn title(front: &mut Front) -> &mut Title {
    match front.stack.first_mut() {
        Some(Screen::Title(t)) => t,
        _ => panic!("title screen"),
    }
}

/// Multiplayer and Realms buttons: active, with a tooltip.
fn online_buttons(t: &Title) -> [(bool, bool); 2] {
    [MULTIPLAYER, REALMS].map(|id| {
        let button = t.panel.get(id).expect("button");
        (button.active, !button.tooltip.is_empty())
    })
}

/// Account services that do not answer: the title screen is laid out without asking the account
/// (the question held the window until they answered or timed out); once the account is read, its
/// refusal greys the buttons out with the reason, with nothing else asking for a new layout.
#[test]
fn title_is_laid_out_before_the_account_is_read() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(tests_opt::W, tests_opt::H);
    let size = (gui.width as i32, gui.height as i32);
    let mut front = Front::new(Vec::new(), "x".into());
    front.open_title(&Options::default(), true);
    let t = title(&mut front);
    t.layout(&gui, size, false, || panic!("the account asked while it is being read"));
    assert_eq!(online_buttons(t), [(true, false), (false, false)], "offered while the account is unknown");
    t.panel.keyboard = true;
    t.layout(&gui, size, true, || Some("title.multiplayer.disabled"));
    assert_eq!(online_buttons(t), [(false, true), (false, true)], "refused once the account is read");
    assert!(t.panel.keyboard, "keyboard navigation kept");
    // Kept as it is afterwards: the account is not asked again on every frame.
    t.layout(&gui, size, true, || panic!("asked again"));
}
