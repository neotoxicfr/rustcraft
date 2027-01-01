//! Chat, signs and shape of the mouse cursor: "Leave Bed" beside the suggestion list, delayed
//! messages, editor of a sign, side buttons of the mouse bound to screen keys, text committed at
//! once by an input method, and what every screen asks the mouse to look like. Those that draw need
//! an installed game and a GPU: skipped without them (`RUSTCRAFT_OPT_REQUIRE=1`: failure).

use rc_client::ChatTag;
use rc_packets::item::ItemStack;
use rc_text::Component;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::bed::{Bed, BedKey};
use crate::chat::Chat;
use crate::commands::{CommandUi, Key};
use crate::gui::{Gui, tests_opt};
use crate::hud::HotbarItems;
use crate::inventory::PlayerInventory;
use crate::keys::{Binds, Input};
use crate::links::{ChatClick, click_in_chat};
use crate::menu::Kind;
use crate::menu_special::Sp;
use crate::screens::{Click, ScreenButton, Screens};
use crate::screens_work::drawing_tests as work;
use crate::tooltips::test_fixture::{FixedWidths, TooltipWorld, world_inputs_lock};
use crate::widgets::{Cursor, take_cursor};

const NONE: ModifiersState = ModifiersState::empty();

/// An interface of 320 × 240 units.
fn small_gui(e: &tests_opt::Env) -> Gui {
    let mut gui = tests_opt::gui(e, tests_opt::ALL);
    gui.begin(960, 720);
    assert_eq!((gui.width, gui.height), (320.0, 240.0));
    gui
}

fn bed_chat() -> (CommandUi, Chat, Bed) {
    let (mut chat, mut bed) = (Chat::default(), Bed::default());
    chat.open("");
    bed.in_bed_chat = true;
    (CommandUi::default(), chat, bed)
}

/// First point of the interface over the line that counts the delayed messages, `also` true there.
fn queue_line_at(chat: &mut Chat, gui: &Gui, also: impl Fn((f32, f32)) -> bool) -> Option<(f32, f32)> {
    let points =
        (0..gui.height as i32).flat_map(|y| (0..gui.width as i32).map(move |x| (x as f32 + 0.5, y as f32 + 0.5)));
    points.filter(|&m| also(m)).find(|&m| {
        let click = chat.style_at(gui, m).and_then(|s| s.click);
        click.is_some_and(|c| c.value == crate::chat::QUEUE_EXPAND)
    })
}

/// "Leave Bed" answers to the left button alone, and after the chat: where a clickable line of the
/// chat covers it, the line is the one clicked. Clicked, it takes the focus the field had; a click on
/// the field gives it back.
#[test]
fn leave_bed_is_clicked_after_the_chat() {
    let Some(e) = tests_opt::env() else { return };
    let gui = small_gui(&e);
    let (mut cmd, mut chat, mut bed) = bed_chat();
    let middle = (160.0, 210.0);
    let mut click = |chat: &mut Chat, bed: &mut Bed, m, left| click_in_chat(&mut cmd, chat, bed, &gui, m, left, false);
    assert_eq!(click(&mut chat, &mut bed, middle, false), ChatClick::Done, "right click");
    assert!(!bed.leave_focused);
    assert_eq!(click(&mut chat, &mut bed, middle, true), ChatClick::LeaveBed);
    assert!(bed.typing_blocked());
    assert_eq!(click(&mut chat, &mut bed, (10.0, 230.0), true), ChatClick::Done, "field");
    assert!(!bed.typing_blocked());

    chat.settings.delay = 60.0;
    chat.add(Component::text("Welcome"), ChatTag::System);
    for _ in 0..1000 {
        chat.add(Component::text("Later"), ChatTag::Secure);
    }
    let over = |m| bed.over_button((gui.width, gui.height), m);
    let both = queue_line_at(&mut chat, &gui, over).expect("the line reaches the button");
    assert!(matches!(click(&mut chat, &mut bed, both, true), ChatClick::Event(_)), "{both:?}");
    bed.in_bed_chat = false;
    assert_eq!(click(&mut chat, &mut bed, middle, true), ChatClick::Done, "ordinary chat");
}

/// Esc closes the suggestion list before it gets the player up; the up arrow gives the focus to the
/// button above the field, which Enter and Space then press and which gets nothing typed.
#[test]
fn leave_bed_keys_come_after_the_suggestion_list() {
    let (_, _, mut bed) = bed_chat();
    let text = |t: &str| Key::Text(t.to_owned());
    for k in [Key::Escape, Key::Up, Key::Down, Key::Tab { shift: false }] {
        assert_eq!(bed.key(true, false, &k), BedKey::Pass, "{k:?}, list shown");
    }
    assert!(!bed.leave_focused);
    assert_eq!(bed.key(false, false, &Key::Escape), BedKey::Leave);
    assert_eq!(bed.key(false, false, &Key::Enter), BedKey::Pass, "message sent");
    assert_eq!(bed.key(false, false, &text(" ")), BedKey::Pass);
    assert_eq!(bed.key(false, false, &Key::Up), BedKey::Pass, "previous message recalled");
    assert_eq!(bed.key(false, false, &text("a")), BedKey::Swallow);
    assert_eq!(bed.key(false, false, &Key::Backspace), BedKey::Swallow);
    assert_eq!(bed.key(false, false, &text(" ")), BedKey::Press);
    assert_eq!(bed.key(false, false, &Key::Enter), BedKey::Press);
    bed.in_bed_chat = false;
    assert_eq!(bed.key(false, false, &Key::Escape), BedKey::Pass, "ordinary chat");
}

/// The delayed messages are only counted on screen once a message has been displayed, like the
/// rest of the chat.
#[test]
fn queue_line_waits_for_a_first_message() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = small_gui(&e);
    let mut chat = Chat::default();
    chat.settings.delay = 60.0;
    chat.add(Component::text("Later"), ChatTag::Secure);
    let mut drawn = |chat: &mut Chat| {
        gui.begin(960, 720);
        chat.draw(&mut gui, &e.queue, 0.0, None);
        tests_opt::layer_bytes(&gui)
    };
    assert_eq!(drawn(&mut chat), drawn(&mut Chat::default()), "empty chat, one message waiting");
    chat.open("");
    let gui = small_gui(&e);
    assert_eq!(queue_line_at(&mut chat, &gui, |_| true), None);
    chat.add(Component::text("Welcome"), ChatTag::System);
    assert!(queue_line_at(&mut chat, &gui, |_| true).is_some());
}

/// Nothing leaves the queue while the game is paused, and the time paused does not count: the last
/// message displayed moves along with the clock.
#[test]
fn delayed_messages_wait_for_the_end_of_the_pause() {
    let mut chat = Chat::default();
    // Shorter than a millisecond: any tick that counts displays the next message.
    chat.settings.delay = 0.0005;
    for _ in 0..3 {
        chat.add(Component::text("Later"), ChatTag::Secure);
    }
    chat.tick_queue();
    let (shown, waiting, last) = chat.queue_state();
    assert_eq!((shown, waiting), (1, 2));
    let last = last.expect("time of the message");
    for _ in 0..40 {
        chat.tick_paused();
    }
    assert_eq!(chat.queue_state(), (1, 2, Some(last + std::time::Duration::from_secs(2))));
    chat.tick_queue();
    let (shown, waiting, _) = chat.queue_state();
    assert_eq!((shown, waiting), (2, 1), "back in the game");
}

/// Colour of the text in the sign editors of the tests.
const SIGN_TEXT: u32 = 0xff10_2030;

/// Smallest and largest coordinates of `corners`, per axis.
fn bounds(corners: &[[f32; 2]]) -> [(f32, f32); 2] {
    std::array::from_fn(|axis| {
        corners.iter().map(|c| c[axis]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
    })
}

/// The text of every sign is drawn at the size of the interface.
#[test]
fn sign_text_is_drawn_at_the_size_of_the_interface() {
    use crate::sign_edit::tests::sign_of;
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut size = |hanging: bool| {
        gui.begin(1600, 900);
        sign_of("WWWW", hanging).draw(&mut gui, &e.queue, None);
        let [x, y] = bounds(&tests_opt::corners_of_colour(&gui, SIGN_TEXT)[1]);
        (x.1 - x.0, y.1 - y.0)
    };
    let (standing, hanging) = (size(false), size(true));
    assert!(hanging.0 > 20.0 && hanging.1 > 4.0, "{hanging:?}");
    assert_eq!(standing, hanging);
}

/// Tab goes from line to line then to "Done", highlighted as under the mouse; the space bar presses it
/// instead of typing.
#[test]
fn sign_done_button_takes_the_focus() {
    use crate::sign_edit::tests::sign_of;
    let (stays, pressed) = ((false, false), (true, true));
    let mut sign = sign_of("ab", false);
    assert_eq!(sign.key(None, KeyCode::Space, NONE, Some(" ")), stays);
    assert_eq!(sign.lines()[0], "ab ");
    for _ in 0..4 {
        assert_eq!(sign.key(None, KeyCode::Tab, NONE, Some("\t")), stays);
    }
    assert_eq!(sign.key(None, KeyCode::KeyC, NONE, Some("c")), stays, "no line has the focus");
    assert_eq!(sign.key(None, KeyCode::Space, NONE, Some(" ")), pressed);
    assert_eq!(sign.lines(), ["ab ", "", "", ""].map(str::to_owned));

    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut drawn = |focused: bool, hovered: bool| {
        let mut sign = sign_of("ab", false);
        for _ in 0..if focused || hovered { 4 } else { 0 } {
            sign.key(None, KeyCode::Tab, NONE, None);
        }
        if hovered {
            sign.press(&gui, (1.0, 1.0), 0, false);
        }
        gui.begin(1600, 900);
        let done = (gui.width / 2.0, gui.height - 15.0);
        take_cursor();
        sign.draw(&mut gui, &e.queue, hovered.then_some(done));
        assert_eq!(take_cursor() == Cursor::Hand, hovered);
        tests_opt::layer_bytes(&gui)
    };
    let hovered = drawn(false, true);
    assert_ne!(drawn(false, false), hovered);
    assert_eq!(drawn(true, false), hovered);
}

/// In a right-to-left language, the cursor within a line and its selection are placed on the text as
/// typed, not as shown.
#[test]
fn sign_cursor_is_measured_on_the_typed_line() {
    use crate::sign_edit::tests::sign_of;
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let english = e.assets.read("assets/minecraft/lang/en_us.json").unwrap_or_default();
    let mut lang = rc_text::Lang::load(&english, None, None);
    lang.bidirectional = true;
    gui.lang = std::sync::Arc::new(lang);
    // A narrow letter then a wide one.
    let typed = crate::gui::plain("\u{5d5}\u{5e9}");
    let mut sign = sign_of("\u{5d5}\u{5e9}", true);
    sign.key(None, KeyCode::Home, NONE, None);
    sign.key(None, KeyCode::ArrowRight, NONE, None);
    gui.begin(1600, 900);
    sign.draw(&mut gui, &e.queue, None);
    let (first, second) = (rc_text::width(&gui, &typed[..1]), rc_text::width(&gui, &typed[1..]));
    assert_ne!(first, second, "letters of the same width");
    let [x, _] = bounds(&tests_opt::corners_of_colour(&gui, SIGN_TEXT)[0]);
    let left = gui.width as i32 / 2 - 30 + (60 - (first + second)) / 2;
    let at = (left + first) as f32;
    assert_eq!(x, (at, at + 1.0));
}

/// Buttons of the mouse as the assignments `options` make them on a screen.
fn screen_button(options: &str, index: u8) -> (bool, Vec<i8>) {
    let mut binds = Binds::default();
    binds.sync(&crate::options::Options::parse(options));
    let input = Input::Mouse(index);
    (binds.is(crate::keys::PICK, input), binds.screen_swaps(input))
}

/// A side button bound to hotbar keys swaps the hovered slot with the first of them, the offhand key alone
/// when it is bound to it; with an item held it puts nothing down, its release sends its own number,
/// which the menu ignores.
#[test]
fn side_buttons_do_what_their_screen_keys_do() {
    let side = 3;
    assert_eq!(screen_button("", side), (false, vec![]));
    let two = "key_key.hotbar.3:key.mouse.4\nkey_key.hotbar.7:key.mouse.4";
    assert_eq!(screen_button(two, side), (false, vec![2]));
    assert_eq!(screen_button(&format!("{two}\nkey_key.swapOffhand:key.mouse.4"), side), (false, vec![40]));
    assert_eq!(screen_button("key_key.pickItem:key.mouse.4", side), (true, vec![]));

    let stack = |item| Some(ItemStack { item, count: 5, added: Vec::new(), removed: Vec::new() });
    let mut inv = PlayerInventory::default();
    inv.menu[9] = stack(1);
    let mut screens = Screens::default();
    let swaps = [2];
    let button = ScreenButton { index: side, picks: false, swaps: &swaps };
    let swapped = screens.press_at(&inv, button, Some(9), false, false, false);
    assert_eq!(swapped, [Click { slot: 9, button: 2, mode: 2 }]);
    assert_eq!(screens.press_at(&inv, button, None, true, false, false), [], "outside the screen");
    let pick = ScreenButton { index: side, picks: true, swaps: &[] };
    let cloned = screens.press_at(&inv, pick, Some(9), false, false, true);
    assert_eq!(cloned, [Click { slot: 9, button: 4, mode: 3 }], "creative mode");
    assert_eq!(screens.press_at(&inv, pick, Some(9), false, false, false), []);

    inv.carried = stack(1);
    assert_eq!(screens.press_at(&inv, button, Some(9), false, false, false), [], "item held");
    let released = screens.release_at(&inv, button, Some(9), false, false);
    assert_eq!(released, [Click { slot: 9, button: 4, mode: 0 }]);
    let world = TooltipWorld::new();
    let rules = crate::screens::ItemRules {
        infos: &world.data.items,
        names: &world.item_names,
        ids: &world.ids,
        data: &world.data,
    };
    let (mut slots, mut carried) = (inv.menu.to_vec(), inv.carried.clone());
    let mut menu = crate::menu::Menu {
        kind: Kind::Player,
        slots: &mut slots,
        carried: &mut carried,
        rules: &rules,
        creative: false,
        trade: None,
        disabled: 0,
    };
    menu.click(9, 4, 0, &mut |_| None);
    assert_eq!((&slots[9], &carried), (&inv.menu[9], &inv.carried));
}

/// Creative inventory, a tab with a grid, an item held and Shift: the left and right buttons coming up
/// over a stack of the hotbar clear its slot. A side button, or the middle one when "Pick Block" is
/// bound elsewhere, leaves it alone: nothing changed, so nothing is sent.
#[test]
fn side_buttons_do_not_clear_the_creative_hotbar() {
    use crate::creative_screen::{CreativeScreen, Hit, Release};
    let stack = |item| Some(ItemStack { item, count: 5, added: Vec::new(), removed: Vec::new() });
    for (index, clears) in [(0, true), (1, true), (2, false), (3, false), (4, false)] {
        let mut menu = vec![None; 46];
        menu[36] = stack(1);
        let before = menu.clone();
        let mut screen = CreativeScreen::default();
        let button = ScreenButton { index, picks: false, swaps: &[] };
        let at = (Some(Hit::Menu(36)), false);
        assert_eq!(screen.press_at(button, at, true, true, false), None);
        assert_eq!(screen.release_at(button, at, true, true), Release::Click(1));
        crate::creative_app::hotbar_shift_click(&mut menu, 36, button.number() as u8);
        assert_eq!(!crate::menu::changed(&before, &menu).is_empty(), clears, "button {index}");
    }
}

/// With an item held, "Drop" and "Pick Block" over a stack still click (the creative inventory throws
/// that stack), while the hotbar keys do nothing. In creative mode, "Pick Block" pressed outside a
/// container clicks on no slot.
#[test]
fn keys_still_click_with_an_item_held() {
    use crate::keys::ScreenKeys;
    use crate::screens::key_on_slot;
    let stack = |item| Some(ItemStack { item, count: 5, added: Vec::new(), removed: Vec::new() });
    let mut inv = PlayerInventory::default();
    inv.menu[9] = stack(1);
    let drop = |all| ScreenKeys { drop: Some(all), ..Default::default() };
    let pick = ScreenKeys { pick: true, ..Default::default() };
    let swap = ScreenKeys { digit: Some(40), ..Default::default() };
    let click = |button, mode| Some(Click { slot: 9, button, mode });
    assert_eq!(key_on_slot(&inv, 9, &swap), click(40, 2));
    for carried in [None, stack(2)] {
        inv.carried = carried;
        assert_eq!(key_on_slot(&inv, 9, &drop(false)), click(0, 4));
        assert_eq!(key_on_slot(&inv, 9, &drop(true)), click(1, 4));
        assert_eq!(key_on_slot(&inv, 9, &pick), click(0, 3));
        assert_eq!(key_on_slot(&inv, 10, &pick), None, "empty slot");
    }
    assert_eq!(key_on_slot(&inv, 9, &swap), None);

    inv.carried = None;
    let middle = ScreenButton { index: 2, picks: true, swaps: &[] };
    let outside = Screens::default().press_at(&inv, middle, None, true, false, true);
    assert_eq!(outside, [Click { slot: -999, button: 2, mode: 3 }]);
}

/// A window resized only places the sign editor anew: the line with the focus keeps it, with its
/// selection.
#[test]
fn resized_sign_editor_keeps_its_focus() {
    use crate::sign_edit::tests::sign_of;
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut sign = sign_of("ab", false);
    sign.key(None, KeyCode::ArrowLeft, ModifiersState::SHIFT, None);
    for size in [(1600, 900), (1000, 600)] {
        gui.begin(size.0, size.1);
        sign.draw(&mut gui, &e.queue, None);
    }
    assert!(sign.press(&gui, (gui.width / 2.0, gui.height - 15.0), 0, false), "button of the new size");
    let mut sign = sign_of("ab", false);
    sign.key(None, KeyCode::ArrowLeft, ModifiersState::SHIFT, None);
    gui.begin(1600, 900);
    sign.draw(&mut gui, &e.queue, None);
    sign.key(None, KeyCode::KeyC, NONE, Some("c"));
    assert_eq!(sign.lines()[0], "ac", "selection replaced");
}

/// A confirmation opened from the in-bed chat comes back to a chat laid out again: its field has the
/// focus, no longer "Leave Bed".
#[test]
fn confirmation_gives_the_focus_back_to_the_field() {
    let (_, mut chat, mut bed) = bed_chat();
    bed.key(false, false, &Key::Up);
    assert!(bed.typing_blocked());
    crate::links::ask(&mut chat, &mut bed, crate::links::tests::link_confirmation("https://example.com"));
    assert!(chat.confirm.is_some() && !bed.typing_blocked());
}

/// The right and lower edges of the suggestion list belong to it, for the mouse shape, the clicks and
/// the wheel; one pixel further, everything goes to the chat.
#[test]
fn suggestion_list_owns_its_edges() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = small_gui(&e);
    let (mut cmd, mut chat, _) = bed_chat();
    cmd.data.players = vec!["Alex".to_owned(), "Alexandra".to_owned()];
    chat.close_with(crate::chat::Exit::Intentional);
    chat.open("Al");
    cmd.text_changed(&mut chat);
    cmd.key(&mut chat, Key::Tab { shift: false });
    cmd.draw(&mut gui, &e.queue, &mut chat, None);
    let mut right = 0;
    for x in 0..320 {
        right = if shape_at((x as f32, 210.0), |m| cmd.draw(&mut gui, &e.queue, &mut chat, m)) == Cursor::Hand {
            x
        } else {
            right
        };
    }
    // The right button takes nothing: the text stays, the list too.
    let typed = |chat: &crate::chat::Chat| chat.input.as_ref().map(|i| i.text.iter().collect::<String>());
    let before = typed(&chat);
    let mut bed = Bed::default();
    let clicked = click_in_chat(&mut cmd, &mut chat, &mut bed, &gui, (10.0, 220.0), false, false);
    assert_eq!((clicked, typed(&chat)), (ChatClick::Done, before));
    assert!(cmd.has_list());
    for (point, inside) in [
        ((right as f32 + 0.5, 210.0), true),
        ((right as f32 + 1.0, 210.0), false),
        ((10.0, 225.5), true),
        ((10.0, 226.0), false),
    ] {
        assert_eq!(cmd.wheel(point, 0.0), inside, "wheel at {point:?}");
        assert_eq!(cmd.click(&mut chat, point), inside, "click at {point:?}");
    }
}

/// A scroll bar held by the mouse: both its vertical edges take it, the scroll follows the motion by
/// the ratio of the content to the free height, and the ends are reached outside the area. Nothing
/// to scroll: nothing to hold.
#[test]
fn held_scroll_bar_follows_the_mouse() {
    use crate::widgets::Bar;
    // 400 of content in 100: a handle of 32, 300 of scroll for 68 of free height.
    let bar = Bar { x: 50, y: 20, h: 100, content: 400 };
    for (m, over) in
        [((50.0, 20.0), true), ((56.0, 119.0), true), ((49.5, 50.0), false), ((56.5, 50.0), false), ((52.0, 120.0), false)]
    {
        assert_eq!(bar.over(m), over, "{m:?}");
    }
    assert!((bar.dragged(0.0, 30.0, 64.0) - 150.0).abs() < 1e-9);
    assert_eq!(bar.dragged(10.0, 60.0, 30.0), 0.0);
    assert_eq!(bar.dragged(200.0, 60.0, 19.0), 0.0);
    assert_eq!(bar.dragged(0.0, 60.0, 121.0), 300.0);
    assert!(!Bar { content: 100, ..bar }.over((52.0, 50.0)));
    for (held, shape) in [(false, Cursor::Hand), (true, Cursor::ResizeNs)] {
        assert_eq!(shape_at((56.9, 50.0), |m| bar.cursor(m, held)), shape);
        assert_eq!(shape_at((57.0, 50.0), |m| bar.cursor(m, held)), Cursor::Arrow);
    }
}

/// Text committed at once by an input method is taken character by character: what fits of it is kept
/// on a full page, and each character renames the item of the anvil.
#[test]
fn committed_text_is_typed_character_by_character() {
    let mut page = crate::book::Area::default();
    let start = format!("{}{}", "\n".repeat(13), "a".repeat(17));
    page.set_value(&start);
    // 19 letters of 6 px fill the last line of the page.
    assert!(page.type_text(&FixedWidths { space: 4.0 }, "bbbbb"));
    assert_eq!(page.value(), format!("{start}bb"));
    assert!(!page.type_text(&FixedWidths { space: 4.0 }, "b"), "full page");

    let mut name = crate::widgets::TextField::new(Vec::new());
    name.set_value("x");
    assert_eq!(crate::screens_work::anvil_typed(&mut name, "\u{65e5}\u{672c}"), ["x\u{65e5}", "x\u{65e5}\u{672c}"]);
}

/// The forward arrow of the book and quill makes the pages up to the hundredth, where it goes away.
#[test]
fn the_forward_arrow_stops_at_the_hundredth_page() {
    use crate::book::{Book, BookAction};
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    let arrow = ((gui.width - 192.0) / 2.0 + 120.0, 165.0);
    let mut book = Book::edit(vec!["page".to_owned()], 0, "me".to_owned());
    let turned = (0..150).filter(|_| {
        let done = book.press(&gui, arrow, 0, false);
        done.iter().any(|a| matches!(a, BookAction::PageTurn))
    });
    assert_eq!(turned.count(), 99);
}

/// The page of the book and quill gets the text of an input method the same way.
#[test]
fn book_page_keeps_what_fits_of_a_committed_text() {
    use crate::book::{Book, BookAction};
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    // 14th line: 18 letters of 6 px, then a letter that fits and those that do not.
    let start = format!("{}{}", "\n".repeat(13), "a".repeat(18));
    let mut book = Book::edit(vec![start.clone()], 0, "me".to_owned());
    book.key(Some(&gui), KeyCode::KeyB, NONE, Some("bbb"));
    let done = (gui.width / 2.0 + 10.0, 200.0);
    let saved = book.press(&gui, done, 0, false).into_iter().find_map(|a| match a {
        BookAction::Save { pages, .. } => Some(pages),
        _ => None,
    });
    assert_eq!(saved, Some(vec![format!("{start}b")]));
}

/// Shape asked for by `draw`, which gets the point to put the mouse on.
fn shape_at(point: (f32, f32), draw: impl FnOnce(Option<(f32, f32)>)) -> Cursor {
    take_cursor();
    draw(Some(point));
    take_cursor()
}

/// Points of a screen, from its corner, and the shape of the mouse there.
type CursorZones = &'static [((i32, i32), Cursor)];

/// The zones to click of the container screens, those of the buttons that cannot be pressed, their
/// name fields and their scroll bars, held or not.
#[test]
fn container_screens_shape_the_mouse() {
    use Cursor::{Arrow, Hand, IBeam, NotAllowed, ResizeNs};
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let offers = |count: usize| -> work::Step {
        Box::new(move |world, c| {
            work::merchant(1, true)(world, c);
            let t = &mut c.extra.trade;
            t.offers = vec![t.offers[0].clone(); count];
        })
    };
    let plain = || -> work::Step { Box::new(|_, _| {}) };
    let screens: Vec<(Sp, work::Step, CursorZones)> = vec![
        // Cells of 18 around the slots of the grid; not the result.
        (Sp::Crafter, plain(), &[((25, 16), Hand), ((78, 69), Hand), ((24, 16), Arrow), ((134, 35), Arrow)]),
        // Two lapis lazuli: the third line is out of reach.
        (
            Sp::Enchant,
            work::enchanting([5, 12, 30], 12_345, 40),
            &[((60, 14), Hand), ((167, 51), Hand), ((60, 52), Arrow), ((59, 14), Arrow)],
        ),
        (
            Sp::Loom,
            work::loom(&[0], false),
            &[((60, 13), Hand), ((74, 13), Hand), ((88, 13), Hand), ((119, 13), NotAllowed), ((119, 69), Arrow)],
        ),
        (Sp::Loom, work::full_loom(17, false), &[((130, 68), Hand)]),
        (Sp::Loom, work::full_loom(17, true), &[((130, 68), ResizeNs)]),
        (
            Sp::Stonecutter,
            work::stonecutter(12, false),
            &[((52, 15), Hand), ((68, 15), Hand), ((51, 15), Arrow), ((119, 15), NotAllowed), ((119, 69), Arrow)],
        ),
        (Sp::Stonecutter, work::stonecutter(13, false), &[((130, 68), Hand)]),
        (Sp::Stonecutter, work::stonecutter(13, true), &[((130, 68), ResizeNs)]),
        (Sp::Merchant, offers(2), &[((5, 18), Hand), ((92, 57), Hand), ((5, 58), Arrow), ((94, 18), NotAllowed)]),
        // The whole bar, its right edge included.
        (Sp::Merchant, offers(8), &[((94, 18), Hand), ((100, 156), Hand), ((101, 46), Arrow), ((94, 157), Arrow)]),
        (
            Sp::Beacon,
            work::beacon(1, None),
            &[
                ((53, 22), Hand),
                ((53, 47), NotAllowed),
                ((164, 107), NotAllowed),
                ((190, 107), Hand),
                ((187, 107), Arrow),
            ],
        ),
        (Sp::Beacon, work::beacon(1, Some("haste")), &[((164, 107), Hand)]),
        (Sp::Anvil, work::naming(true), &[((62, 24), IBeam), ((164, 35), IBeam), ((61, 24), Arrow)]),
        (Sp::Anvil, work::naming(false), &[((62, 24), NotAllowed)]),
    ];
    for (k, (screen, step, shapes)) in screens.into_iter().enumerate() {
        let kind = Kind::Special(screen);
        let mut inventory = PlayerInventory::default();
        inventory.open(1, kind, Some(Component::text("Title")));
        step(&world, inventory.container.as_mut().expect("menu"));
        let mut open = Screens::default();
        open.open = true;
        for &((x, y), expected) in shapes {
            gui.begin(1600, 900);
            let slots = crate::screens::current(&inventory).1.len();
            let (gx, gy, ..) = crate::screens::origin(&gui, kind, slots, (false, false));
            let it = HotbarItems { inv: &inventory, ..world.items() };
            let point = ((gx + x) as f32, (gy + y) as f32);
            let shape = shape_at(point, |mouse| open.draw(&mut gui, &e.queue, &inventory, &it, mouse));
            assert_eq!(shape, expected, "{screen:?} (case {k}) at ({x}, {y})");
        }
    }
}

/// The creative inventory: the other tabs, the scroll bar and the search field.
#[test]
fn creative_inventory_shapes_the_mouse() {
    use crate::creative::{Params, Received};
    use rc_data::CreativeKind;
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let tabs = &world.data.creative.tabs;
    let first_tab = tabs.iter().position(|t| (t.row, t.column) == (0, 0) && !t.right).expect("first tab");
    let search = tabs.iter().position(|t| t.kind == CreativeKind::Search).expect("search tab");
    let mut screen = crate::creative_screen::CreativeScreen::default();
    screen.open = true;
    screen.select(&world.data, first_tab, &[]);
    let inventory = PlayerInventory::default();
    let mut at = |screen: &mut crate::creative_screen::CreativeScreen, (x, y): (i32, i32)| {
        gui.begin(1600, 900);
        let (gx, gy) = crate::creative_screen::origin(&gui);
        let it = HotbarItems { inv: &inventory, ..world.items() };
        shape_at(((gx + x) as f32, (gy + y) as f32), |mouse| {
            screen.draw(&mut gui, &e.queue, &inventory, &it, mouse, &[], 0.0);
        })
    };
    assert_eq!(at(&mut screen, (175, 18)), Cursor::NotAllowed, "nothing to scroll");
    let params = Params { features: vec!["minecraft:vanilla".to_owned()], permission: false, generation: 0 };
    screen.update_lists(&world.data, &Received::default(), params, &[], None);
    assert_eq!(at(&mut screen, (10, -20)), Cursor::Arrow, "the tab shown");
    assert_eq!(at(&mut screen, (27, -28)), Cursor::Hand, "the next one");
    assert_eq!(at(&mut screen, (26, -27)), Cursor::Arrow, "between them");
    assert_eq!(at(&mut screen, (27, -29)), Cursor::Arrow, "above");
    assert_eq!(at(&mut screen, (188, 129)), Cursor::Hand);
    screen.bar_drag = true;
    assert_eq!(at(&mut screen, (188, 129)), Cursor::ResizeNs);
    assert_eq!(at(&mut screen, (100, 6)), Cursor::Arrow, "no search here");
    screen.select(&world.data, search, &[]);
    assert_eq!(at(&mut screen, (82, 6)), Cursor::IBeam);
}

/// The recipe book: its button, its field, the filter, the other tabs, the page arrows and its
/// recipes.
#[test]
fn recipe_book_shapes_the_mouse() {
    use crate::recipe_book::{Ctx, RecipeBook};
    use rc_client::recipes::{RecipeDisplay, RecipeEntry, RecipeEvent, SlotDisplay};
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
    let (session, _peer) = rc_client::memory::session(data, 1).expect("in-memory link");
    let received = crate::creative::Received::default();
    let ctx = Ctx { data: &world.data, rec: &received, item_names: &world.item_names };
    let categories = world.data.registry("minecraft:recipe_book_category").expect("recipe categories");
    let misc = categories.entries.iter().position(|c| c.ends_with("crafting_misc")).expect("category") as i32;
    let entry = |id: i32| RecipeEntry {
        id,
        display: RecipeDisplay::Shapeless {
            ingredients: vec![SlotDisplay::Item(1)],
            result: SlotDisplay::Item(1),
            station: SlotDisplay::Empty,
        },
        group: None,
        category: misc,
        requirements: None,
    };
    let mut book = RecipeBook::new();
    // Three pages of 20.
    book.on_event(RecipeEvent::Add((1..=41).map(|id| (entry(id), 0)).collect(), true), &ctx);
    book.settings[0] = (true, false);
    book.on_screen(Kind::Player);
    let inventory = PlayerInventory::default();
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut at = |from_screen: bool, (x, y): (i32, i32)| {
        gui.begin(1600, 900);
        let (w, h) = (gui.width as i32, gui.height as i32);
        let (gx, gy, ..) = crate::screens::origin(&gui, Kind::Player, 46, (true, false));
        let (bx, by) = if from_screen { (gx, gy) } else { ((w - 147) / 2 - 86, (h - 166) / 2) };
        let it = HotbarItems { inv: &inventory, ..world.items() };
        shape_at(((bx + x) as f32, (by + y) as f32), |mouse| {
            book.draw(&mut gui, &e.queue, &inventory, &it, &[], &ctx, mouse, &session.link);
        })
    };
    assert_eq!(at(true, (104, 61)), Cursor::Hand, "button of the book");
    for (point, expected) in [
        ((25, 13), Cursor::IBeam),
        ((105, 26), Cursor::IBeam),
        ((110, 12), Cursor::Hand),
        ((-28, 10), Cursor::Arrow),
        ((-28, 32), Cursor::Hand),
        ((93, 137), Cursor::Hand),
        ((38, 137), Cursor::Arrow),
        ((20, 40), Cursor::Hand),
    ] {
        assert_eq!(at(false, point), expected, "{point:?}");
    }
}

/// The book and quill, then its signing screen: page and title are text fields, arrows and buttons
/// take a hand, "Sign and Close" refuses while there is no title.
#[test]
fn book_screen_shapes_the_mouse() {
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    let middle = gui.width as i32 / 2;
    let left = (gui.width as i32 - 192) / 2;
    let mut book = crate::book::Book::edit(vec!["page".to_owned()], 0, "me".to_owned());
    let mut at = |book: &mut crate::book::Book, (x, y): (i32, i32)| {
        gui.begin(1600, 900);
        shape_at((x as f32, y as f32), |mouse| book.draw(&mut gui, &e.queue, &world.items(), mouse, 0.0))
    };
    assert_eq!(at(&mut book, (middle, 60)), Cursor::IBeam, "page");
    assert_eq!(at(&mut book, (left + 120, 168)), Cursor::Hand, "next page");
    assert_eq!(at(&mut book, (left + 50, 168)), Cursor::Arrow, "no previous page");
    assert_eq!(at(&mut book, (middle - 100, 196)), Cursor::Hand, "sign");
    let mut same_size = tests_opt::gui(&e, tests_opt::ALL);
    same_size.begin(1600, 900);
    book.press(&same_size, ((middle - 90) as f32, 200.0), 0, false);
    assert_eq!(at(&mut book, (middle - 50, 55)), Cursor::IBeam, "title");
    assert_eq!(at(&mut book, (middle - 100, 196)), Cursor::NotAllowed, "sign and close");
    assert_eq!(at(&mut book, (middle + 2, 196)), Cursor::Hand, "cancel");
}

/// The buttons of the death screen refuse the mouse for its first second.
#[test]
fn death_buttons_shape_the_mouse() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut screen = crate::death::DeathScreen::new(None, false, 0);
    let mut at = |screen: &mut crate::death::DeathScreen, x: i32| {
        gui.begin(1600, 900);
        let point = ((gui.width as i32 / 2 + x) as f32, (gui.height as i32 / 4 + 72) as f32);
        shape_at(point, |mouse| screen.draw(&mut gui, &e.queue, mouse))
    };
    assert_eq!(at(&mut screen, -100), Cursor::NotAllowed);
    for _ in 0..20 {
        screen.tick();
    }
    assert_eq!(at(&mut screen, -100), Cursor::Hand);
    assert_eq!(at(&mut screen, -101), Cursor::Arrow);
}

/// The open chat: its field, its suggestion list down to the lower edge, "Leave Bed"; and the
/// confirmation of a link, whose shape owes nothing to the screen underneath.
#[test]
fn open_chat_shapes_the_mouse() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = small_gui(&e);
    let (mut cmd, mut chat, mut bed) = bed_chat();
    let mut at = |cmd: &mut CommandUi, chat: &mut Chat, point: (f32, f32)| {
        gui.begin(960, 720);
        shape_at(point, |mouse| {
            chat.draw(&mut gui, &e.queue, 0.0, mouse);
            bed.draw(&mut gui, &e.queue, mouse, true, 0.0);
            cmd.draw(&mut gui, &e.queue, chat, mouse);
        })
    };
    assert_eq!(at(&mut cmd, &mut chat, (4.0, 228.0)), Cursor::IBeam);
    assert_eq!(at(&mut cmd, &mut chat, (3.0, 228.0)), Cursor::Arrow);
    assert_eq!(at(&mut cmd, &mut chat, (160.0, 200.0)), Cursor::Hand, "Leave Bed");
    assert_eq!(at(&mut cmd, &mut chat, (10.0, 218.0)), Cursor::Arrow);
    cmd.data.players = vec!["Alex".to_owned(), "Alexandra".to_owned()];
    chat.close_with(crate::chat::Exit::Intentional);
    chat.open("Al");
    cmd.text_changed(&mut chat);
    cmd.key(&mut chat, Key::Tab { shift: false });
    // Two lines of 12, ending 3 above the field.
    assert_eq!(at(&mut cmd, &mut chat, (10.0, 201.0)), Cursor::Hand, "first name");
    assert_eq!(at(&mut cmd, &mut chat, (10.0, 225.0)), Cursor::Hand, "lower edge of the list");
    assert_eq!(at(&mut cmd, &mut chat, (10.0, 226.0)), Cursor::Arrow);

    chat.confirm = Some(crate::links::tests::link_confirmation("https://example.com"));
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let (items, received) = (world.items(), crate::creative::Received::default());
    let tips = crate::links::ItemTips { items: &items, enchantments: &world.enchantments, received: &received };
    let mut over = |chat: &mut Chat, point: (f32, f32)| {
        gui.begin(960, 720);
        shape_at(point, |mouse| {
            crate::widgets::request_cursor(Cursor::IBeam);
            let backdrop = crate::widgets::MenuBackdrop::default();
            crate::links::draw_overlay(&mut gui, &e.queue, chat, None, None, mouse, tips, backdrop);
        })
    };
    assert_eq!(over(&mut chat, (1.0, 1.0)), Cursor::Arrow, "nothing there");
    let confirm = chat.confirm.as_ref().expect("confirmation");
    let mut points = (0..240).flat_map(|y| (0..320).map(move |x| (x as f32, y as f32)));
    let button = points.find(|&m| confirm.hit(m).is_some()).expect("a button");
    assert_eq!(over(&mut chat, button), Cursor::Hand);
}

/// The advancements: another tab takes a hand; content being dragged shows the ways it can go,
/// whatever is under the mouse, and nothing when it stands still.
#[test]
fn advancements_shape_the_mouse() {
    use crate::advancements::Advancements;
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut adv = Advancements::default();
    adv.apply(crate::advancements_screen::equivalence_tests::frozen_tree());
    let mut screen = crate::advancements_screen::AdvancementsScreen::new(&mut adv, true, false);
    gui.begin(1600, 900);
    let (gx, gy) = ((gui.width as i32 - 252) / 2, (gui.height as i32 - 140) / 2);
    let point = |x: i32, y: i32| ((gx + x) as f32, (gy + y) as f32);
    let (first_tab, second_tab, content) = (point(14, -14), point(46, -14), point(120, 70));
    macro_rules! at {
        ($point:expr) => {{
            gui.begin(1600, 900);
            shape_at($point, |mouse| {
                screen.draw(&mut gui, &e.queue, &world.items(), &mut adv, &e.assets, 0, mouse, 0.0)
            })
        }};
    }
    assert_eq!(at!(first_tab), Cursor::Arrow, "the tab shown");
    assert_eq!(at!(second_tab), Cursor::Hand);
    assert_eq!(at!(content), Cursor::Arrow);
    screen.press(&gui, &mut adv, content, 0);
    screen.motion(&gui, &mut adv, point(110, 60));
    assert_eq!(at!(content), Cursor::ResizeAll);
    assert_eq!(at!(second_tab), Cursor::ResizeAll, "still dragging");
    screen.release();
    assert_eq!(at!(second_tab), Cursor::Hand);
    // The second tab holds one advancement: nothing to scroll.
    screen.press(&gui, &mut adv, second_tab, 0);
    screen.release();
    screen.press(&gui, &mut adv, content, 0);
    screen.motion(&gui, &mut adv, point(110, 60));
    assert_eq!(at!(content), Cursor::Arrow);
}

/// Creative inventory, an item held and a button of the mouse down (a drag is begun): "Drop" still
/// throws the stack under the mouse, of the grid or of the hotbar, and the hotbar keys do nothing.
#[test]
fn drop_key_works_while_a_button_holds_an_item() {
    use crate::creative_screen::{CreativeScreen, Hit};
    use crate::keys::ScreenKeys;
    let stack = |item| Some(ItemStack { item, count: 5, added: Vec::new(), removed: Vec::new() });
    let mut inv = PlayerInventory { carried: stack(3), ..Default::default() };
    inv.menu[36] = stack(1);
    let mut screen = CreativeScreen::default();
    screen.show_stacks(&[stack(2)]);
    let left = ScreenButton { index: 0, picks: false, swaps: &[] };
    assert_eq!(screen.press_at(left, (Some(Hit::Menu(36)), false), true, false, false), None);
    assert!(screen.drag.is_some());
    let key = |hit, keys: ScreenKeys| keys.steps().map(|step| screen.key_on(&inv, hit, &step));
    let drop = |all| ScreenKeys { drop: Some(all), ..Default::default() };
    for hit in [Hit::Grid(0), Hit::Menu(36)] {
        assert_eq!(key(hit, drop(false)), [None, Some((0, 4))]);
        assert_eq!(key(hit, drop(true)), [None, Some((1, 4))]);
        assert_eq!(key(hit, ScreenKeys { digit: Some(3), ..Default::default() }), [None, None]);
    }
    for hit in [Hit::Grid(1), Hit::Menu(37), Hit::Trash] {
        assert_eq!(key(hit, drop(false)), [None, None], "empty slot");
    }
}

/// Creative inventory, an item held and a button coming up outside the screen. On a tab with a grid,
/// left throws everything and right a single item, even when "Pick Block" is bound to them; on the
/// inventory tab "Pick Block" throws nothing.
#[test]
fn pick_block_on_a_main_button_still_throws_outside_the_grid_tabs() {
    use crate::creative_app::thrown_outside;
    use crate::creative_screen::{CreativeScreen, Release};
    let thrown = |inventory_tab: bool, index: u8, picks: bool| {
        let mut screen = CreativeScreen::default();
        let button = ScreenButton { index, picks, swaps: &[] };
        assert_eq!(screen.press_at(button, (None, true), true, false, false), None);
        match screen.release_at(button, (None, true), true, false) {
            Release::Click(mode) => thrown_outside(inventory_tab, button.number() as u8, mode, 5),
            Release::Nothing => 0,
            _ => panic!("neither a drag nor a double click"),
        }
    };
    for (index, grid, inventory) in [(0, 5, 5), (1, 1, 5), (2, 0, 5), (3, 0, 5)] {
        assert_eq!(thrown(false, index, false), grid, "grid, button {index}");
        assert_eq!(thrown(true, index, false), inventory, "inventory, button {index}");
        assert_eq!(thrown(false, index, true), grid, "grid, \"Pick Block\" on button {index}");
        assert_eq!(thrown(true, index, true), 0, "inventory, \"Pick Block\" on button {index}");
    }
}

/// A key bound to a hotbar slot and to "Drop" or "Pick Block" swaps, then acts on what the slot holds
/// once swapped, in the container screens as in the creative inventory.
#[test]
fn a_key_bound_twice_swaps_then_acts() {
    use crate::creative_screen::{CreativeScreen, Hit};
    use crate::keys::ScreenKeys;
    use crate::screens::key_on_slot;
    let stack = |item, count| Some(ItemStack { item, count, added: Vec::new(), removed: Vec::new() });
    let world = TooltipWorld::new();
    let rules = crate::screens::ItemRules {
        infos: &world.data.items,
        names: &world.item_names,
        ids: &world.ids,
        data: &world.data,
    };
    let both = ScreenKeys { digit: Some(0), drop: Some(false), ..Default::default() };
    let pick = ScreenKeys { pick: true, ..both };
    // Hovered slot and hotbar before, clicks sent, hovered slot after.
    for (keys, hotbar, clicks, after) in [
        (both, stack(2, 5), [Some((0, 2)), Some((0, 4))], stack(2, 4)),
        (both, None, [Some((0, 2)), None], None),
        (pick, stack(2, 5), [Some((0, 2)), Some((0, 3))], stack(2, 5)),
    ] {
        let mut inv = PlayerInventory::default();
        (inv.menu[9], inv.menu[36]) = (stack(1, 5), hotbar);
        let sent = keys.steps().map(|step| {
            let click = key_on_slot(&inv, 9, &step);
            let creative = CreativeScreen::default().key_on(&inv, Hit::Menu(9), &step);
            assert_eq!(creative, click.map(|c| (c.button, c.mode)));
            let c = click?;
            let mut menu = crate::menu::Menu {
                kind: Kind::Player,
                slots: &mut inv.menu,
                carried: &mut inv.carried,
                rules: &rules,
                creative: false,
                trade: None,
                disabled: 0,
            };
            menu.click(c.slot, c.button, c.mode, &mut |to| Some(36 + to as usize));
            creative
        });
        assert_eq!(sent, clicks);
        assert_eq!((&inv.menu[9], &inv.menu[36]), (&after, &stack(1, 5)));
    }
}

/// Search field of the creative inventory: a digit swaps by the slot its key is bound to, whatever the
/// digit, keypad included; a key that is no digit, or is bound to no slot, is typed.
#[test]
fn search_field_digits_follow_the_hotbar_keys() {
    let options = "key_key.hotbar.1:key.keyboard.5\nkey_key.hotbar.5:key.keyboard.r\n\
        key_key.swapOffhand:key.keyboard.0\nkey_key.hotbar.2:key.keyboard.keypad.9";
    let mut binds = Binds::default();
    binds.sync(&crate::options::Options::parse(options));
    let swaps = [KeyCode::Digit5, KeyCode::KeyR, KeyCode::Digit0, KeyCode::Numpad9, KeyCode::Digit2, KeyCode::Digit3];
    assert_eq!(swaps.map(|k| binds.search_swap(k)), [Some(0), None, Some(40), Some(1), None, Some(2)]);
}
