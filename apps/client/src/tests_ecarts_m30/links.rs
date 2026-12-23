//! Screens over one another: the confirmation of a link, the server dialog, the chat under it.

use super::*;
use rc_proto::nbt::Nbt;

/// Under a server dialog the open chat no longer takes the mouse: before, it swallowed every click
/// and move, and the dialog could not be used.
#[test]
fn the_chat_leaves_the_mouse_to_the_dialog() {
    assert!(chat_takes_mouse(true, false, false));
    assert!(!chat_takes_mouse(true, false, true), "dialog over the chat");
    assert!(!chat_takes_mouse(true, true, false), "menu over the chat");
    assert!(!chat_takes_mouse(false, false, false), "chat closed");
}

/// Another world, or a screen the game shows by itself: the dialog, its confirmation, the menu it hid
/// and the chat under it all leave; before, the dialog of the former world stayed over the new one.
#[test]
fn another_screen_of_the_game_takes_the_place_of_the_dialog() {
    let field = |k: &str, v: &str| (k.to_owned(), Nbt::String(v.to_owned()));
    let notice = Nbt::Compound(vec![field("type", "minecraft:notice"), field("title", "T")]);
    let notice = crate::dialog::Dialog::parse(&notice, &[], &|_| Vec::new()).expect("dialog");
    let mut shown = Some(crate::dialog::Screen::new(notice, false));
    let mut chat = crate::chat::Chat::default();
    chat.open("half a sentence");
    let link = Kind::Link("https://example.com".into());
    chat.confirm = Some(Confirm::new(link, Origin::Dialog(crate::dialog::After::Close)));
    let mut menus = crate::menus::Menus::default();
    menus.open(crate::menus::Id::Video, false);
    menus.set_aside();
    crate::dialog::leave(&mut shown, &mut chat, &mut menus);
    assert!(shown.is_none() && chat.confirm.is_none() && !chat.is_open());
    menus.bring_back();
    assert!(!menus.is_open());
}
