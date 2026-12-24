//! The advancements screen under a server dialog.

use super::*;
use rc_proto_v777::advancements::{Added, Display, UpdateAdvancements};

fn root(id: &str) -> Added {
    let display = Display {
        title: None,
        description: None,
        icon: rc_proto_v777::item::ItemStack { item: 1, count: 1, added: Vec::new(), removed: Vec::new() },
        frame: 0,
        background: Some("minecraft:gui/advancements/backgrounds/stone".into()),
        toast: false,
        hidden: false,
    };
    Added { id: id.into(), parent: None, display: Some(display), requirements: Vec::new(), x: 0.0, y: 0.0 }
}

fn tree(roots: &[&str]) -> UpdateAdvancements {
    let added = roots.iter().map(|r| root(r)).collect();
    UpdateAdvancements { reset: true, added, removed: Vec::new(), progress: Vec::new(), show: false }
}

/// Advancements opened from the pause menu, then a dialog: the screen is neither drawn nor given the
/// input (both ask `visible`), the server hears that it is closed, and it is back after the dialog.
/// Before, it was still drawn over the dialog, which got the clicks.
#[test]
fn a_dialog_takes_the_place_of_the_advancements() {
    let mut p = Progression::default();
    p.adv.apply(tree(&["story/root", "nether/root"]));
    let mut s = AdvancementsScreen::new(&mut p.adv, true, false);
    s.outgoing.clear();
    s.cover();
    assert_eq!(s.outgoing, [None], "screen closed");
    p.screen = Some(Screen::Advancements(Box::new(s)));
    assert!(p.visible(true).is_none(), "under the dialog");
    assert!(matches!(p.visible(false), Some(Screen::Advancements(s)) if s.parent), "back after it");
}
