//! Screens over one another: the confirmation of a link, the server dialog, the chat under it.

use super::*;
use rc_client::Event;
use rc_proto::nbt::Nbt;
use winit::keyboard::{KeyCode, ModifiersState};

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

/// The screens a dialog had taken the place of leave with it: a book read, the creative inventory, a
/// container; before, the book stayed over the chest the server opened and kept every input.
#[test]
fn the_screens_under_a_dialog_leave_with_it() {
    let mut overlay = Some(crate::special::Overlay::Book(Box::new(crate::book::Book::read(Vec::new()))));
    let mut creative = crate::creative_screen::CreativeScreen::default();
    creative.open = true;
    let mut screens = crate::screens::Screens::default();
    let mut inventory = crate::inventory::PlayerInventory::default();
    inventory.open(3, crate::menu::Kind::from_registry(2), None);
    screens.show();
    crate::dialog::drop_screens(&mut overlay, &mut creative, &mut screens, &mut inventory);
    assert!(overlay.is_none() && !creative.open && !screens.open && inventory.container.is_none());
}

/// What the server sends that puts another screen in place of the one shown: a world, a container
/// opened or closed, the inventory of a mount; the loading of a world alone spares the chat.
#[test]
fn the_events_that_clear_the_screen() {
    let height = rc_proto_v777::config::DimensionHeight { min_y: -64, height: 384, nether_light: false };
    let overworld = || "minecraft:overworld".to_owned();
    let login = rc_proto_v777::config::Login {
        player_id: 1,
        hardcore: false,
        dimensions: Vec::new(),
        max_players: 8,
        view_distance: 8,
        simulation_distance: 8,
        reduced_debug_info: false,
        show_death_screen: true,
        limited_crafting: false,
        spawn: rc_proto_v777::config::SpawnInfo {
            dimension_type: 0,
            dimension: overworld(),
            hashed_seed: 0,
            game_mode: 0,
            previous_game_mode: None,
            debug: false,
            flat: false,
            last_death: None,
            portal_cooldown: 0,
            sea_level: 63,
        },
        online_mode: false,
        enforces_secure_chat: false,
    };
    let spawn = Box::new(login.spawn.clone());
    let joined = Event::Joined {
        login: Box::new(login),
        height,
        biomes: Vec::new(),
        types: Default::default(),
        dimension: overworld(),
        flat: false,
    };
    let respawn = Event::Respawn { spawn, height, dimension: overworld(), keep: 0 };
    let clears = |ev: &Event, chat: bool, mount: bool| crate::dialog::screen_cleared_by(ev, || chat, |_, _| mount);
    for world in [&joined, &respawn] {
        assert!(clears(world, false, false) && !clears(world, true, false), "the chat alone comes back");
    }
    for container in [&Event::OpenScreen { window: 1, kind: 2, title: None }, &Event::ContainerClosed] {
        assert!(clears(container, false, false) && clears(container, true, false));
    }
    let mount = Event::MountScreen { window: 1, columns: 5, entity: 7 };
    assert!(clears(&mount, true, true) && !clears(&mount, true, false), "an entity without an inventory opens nothing");
    for other in [Event::ClearDialog, Event::SimulationDistance(5), Event::OpenBook(0)] {
        assert!(!clears(&other, false, true), "nothing shown changes, or its own screen decides");
    }
}

/// Back in configuration, the dialog of the world leaves, the one received in configuration stays.
#[test]
fn a_dialog_of_the_configuration_survives_the_world() {
    let field = |k: &str, v: &str| (k.to_owned(), Nbt::String(v.to_owned()));
    let notice = Nbt::Compound(vec![field("type", "minecraft:notice"), field("title", "T")]);
    let shown = |configuration: bool| {
        crate::dialog::Screen::new(crate::dialog::Dialog::parse(&notice, &[], &|_| Vec::new()).expect("dialog"), configuration)
    };
    assert!(crate::dialog::leaves_with_the_world(None));
    assert!(crate::dialog::leaves_with_the_world(Some(&shown(false))));
    assert!(!crate::dialog::leaves_with_the_world(Some(&shown(true))));
}

/// The confirmation answers to Tab and Enter, its first button chosen at once after the keyboard, and
/// Escape is its last button without the click; before, only the mouse and Escape worked.
#[test]
fn a_confirmation_answers_to_the_keyboard() {
    let none = ModifiersState::empty();
    let mut c = Confirm::new(Kind::Link("https://example.com".into()), Origin::Chat);
    let press = |c: &mut Confirm, k: KeyCode| {
        let mut ev = Vec::new();
        c.panel.key(k, none, &mut ev);
        c.answer(&ev, false)
    };
    assert_eq!(press(&mut c, KeyCode::Enter), None, "opened with the mouse: nothing chosen");
    c.panel.initial_focus(true);
    assert_eq!(press(&mut c, KeyCode::Enter), Some((0, true)));
    assert_eq!(press(&mut c, KeyCode::Tab), None);
    assert_eq!(press(&mut c, KeyCode::Enter), Some((1, true)));
    assert_eq!(c.answer(&[], true), Some((2, false)));
    let command = Kind::Command { command: "help".into(), key: "k", accept: Accept::Run };
    assert_eq!(Confirm::new(command, Origin::Book).answer(&[], true), Some((1, false)));
}
