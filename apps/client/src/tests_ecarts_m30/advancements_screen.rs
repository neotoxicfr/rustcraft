//! The advancements screen back after another screen took its place.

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

/// Oddity of the game: once back, the screen no longer follows the advancements. A click on a tab still
/// tells the server, the tab shown stays, and so do the tabs after a new tree.
#[test]
fn a_screen_covered_once_stays_as_it_was() {
    let mut adv = Advancements::default();
    adv.apply(tree(&["a", "b"]));
    let mut s = AdvancementsScreen::new(&mut adv, false, false);
    s.select(1, &mut adv);
    assert_eq!(s.selected, Some(1), "followed before");
    s.outgoing.clear();
    s.cover();
    s.select(0, &mut adv);
    s.sync(&mut adv);
    assert_eq!(s.outgoing, [None, Some("a".to_owned())]);
    assert_eq!((s.selected, adv.selected_tab.as_deref()), (Some(1), Some("a")));
    adv.apply(tree(&["c"]));
    s.sync(&mut adv);
    assert_eq!(s.tabs.iter().map(|t| t.root.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}
