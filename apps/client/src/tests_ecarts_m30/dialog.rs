//! Keyboard, wheel, focus and clicks in the body of a server dialog, and what its actions lead to.
//! The tests with a layout need an installed game and a GPU: skipped without.

use super::*;
use crate::gui::tests_opt;

const NONE: ModifiersState = ModifiersState::empty();

fn dialog(json: &str) -> Dialog {
    let v: serde_json::Value = serde_json::from_str(json).expect("JSON");
    Dialog::parse(&json_to_nbt(&v), &[], &|_| Vec::new()).expect("dialog")
}

/// Screen of `json` laid out in an interface of 800 × 450 units.
fn laid_out(gui: &Gui, json: &str) -> Screen {
    let mut s = Screen::new(dialog(json), false);
    s.build(gui);
    s.place(gui.width as i32, gui.height as i32);
    s
}

fn interface() -> Option<Gui> {
    let mut gui = tests_opt::gui(&tests_opt::env()?, tests_opt::ALL);
    gui.begin(1600, 900);
    Some(gui)
}

fn ui(s: &Screen) -> &Ui {
    s.ui.as_ref().expect("laid out")
}

fn focus(s: &Screen) -> Option<u32> {
    let p = &ui(s).panel;
    p.focus.map(|i| p.widgets[i].id)
}

fn scroll(s: &Screen) -> f64 {
    ui(s).panel.list.as_ref().expect("body").scroll
}

fn wheel(s: &mut Screen, gui: &Gui, at: (f32, f32), notches: f32) {
    s.input(&crate::keys::wheel_event(notches), Some(at), gui, NONE, false);
}

/// Centre of the component `id` on the screen.
fn middle(s: &Screen, id: u32) -> (f32, f32) {
    let w = ui(s).panel.widgets.iter().find(|w| w.id == id).expect("component");
    let (x, y) = if w.in_list { (w.x, ui(s).at(0, w.y).1) } else { (w.x, w.y) };
    ((x + w.w / 2) as f32, (y + w.h / 2) as f32)
}

const LINK: &str = r#"{"text":"open","click_event":{"action":"open_url","url":"https://example.com"},
    "hover_event":{"action":"show_text","value":"tip"}}"#;

/// Tab goes through the warning button, then the body from top to bottom (message, item, multi-line
/// input), then the footer; before, messages, items and multi-line inputs were left out.
#[test]
fn tab_goes_through_the_whole_dialog() {
    let Some(gui) = interface() else { return };
    let mut s = laid_out(
        &gui,
        r#"{"type":"notice","title":"T",
        "body":[{"type":"plain_message","contents":"Hello"},{"type":"item","item":{"id":"minecraft:stone"}}],
        "inputs":[{"type":"text","key":"k","label":"L","multiline":{"height":60}}]}"#,
    );
    let mut seen = Vec::new();
    for _ in 0..5 {
        s.key(&gui, KeyCode::Tab, None, NONE, false);
        seen.push(focus(&s).expect("focus"));
    }
    assert_eq!(seen, [WARN, TEXT, ITEM, MULTI, FOOT]);
    // The multi-line input takes the letters and the arrows, Tab leaves it.
    s.key(&gui, KeyCode::Tab, None, ModifiersState::SHIFT, false);
    assert_eq!(ui(&s).multi_focus(), Some(0));
    s.key(&gui, KeyCode::KeyA, Some("a"), NONE, false);
    s.key(&gui, KeyCode::Enter, None, NONE, false);
    s.key(&gui, KeyCode::KeyB, Some("b"), NONE, false);
    s.key(&gui, KeyCode::ArrowUp, None, NONE, false);
    assert_eq!((focus(&s), s.values()[0].text.as_str()), (Some(MULTI), "a\\nb"));
}

/// Something like an e-mail address typed in an input, on one line or several: red text for good and a
/// tooltip. The text the server put there is not looked at.
#[test]
fn an_address_typed_in_an_input_is_warned_of() {
    let Some(gui) = interface() else { return };
    let mut s = laid_out(
        &gui,
        r#"{"type":"notice","title":"T","inputs":[{"type":"text","key":"a","label":"L","initial":"a@b.c","max_length":99},
        {"type":"text","key":"b","label":"L","max_length":99,"multiline":{"height":60}}]}"#,
    );
    let state = |s: &Screen, id: u32| {
        let w = ui(s).panel.get(id).expect("input");
        let color = match &w.kind {
            crate::widgets::Kind::Field(t) => t.text_color,
            _ => ui(s).multis[0].text_color,
        };
        (color, w.tooltip.is_empty())
    };
    const PLAIN: (u32, bool) = (0xffe0_e0e0, true);
    const WARNED: (u32, bool) = (0xffff_0000, false);
    s.ui.as_mut().expect("laid out").panel.focus_widget(super::INPUT);
    assert_eq!(state(&s, super::INPUT), PLAIN, "written by the server");
    s.key(&gui, KeyCode::KeyD, Some("d"), NONE, false);
    assert_eq!(state(&s, super::INPUT), WARNED);
    s.ui.as_mut().expect("laid out").panel.focus_widget(MULTI + 1);
    s.ui.as_mut().expect("laid out").panel.focus_widget(MULTI);
    for (text, wanted) in [("me@", PLAIN), ("host", PLAIN), (".", PLAIN), (" x", PLAIN), (" me@host.x", WARNED)] {
        s.key(&gui, KeyCode::KeyX, Some(text), NONE, false);
        assert_eq!(state(&s, MULTI), wanted, "{text}");
    }
    s.key(&gui, KeyCode::Backspace, None, NONE, false);
    s.key(&gui, KeyCode::Backspace, None, NONE, false);
    assert_eq!(state(&s, MULTI), WARNED, "for good");
}

/// A dialog that comes after a key such as Tab gives the focus to its first component at once.
#[test]
fn a_dialog_opened_with_the_keyboard_starts_focused() {
    let Some(gui) = interface() else { return };
    let mut first = laid_out(&gui, r#"{"type":"notice","title":"T"}"#);
    assert_eq!(focus(&first), None);
    first.key(&gui, KeyCode::Tab, None, NONE, false);
    let mut next = Screen::new(dialog(r#"{"type":"notice","title":"U"}"#), false);
    first.hand_over(&mut next);
    next.build(&gui);
    assert_eq!(focus(&next), Some(WARN));
}

/// The wheel scrolls the body wherever the mouse is, over a multi-line input that has something to
/// scroll too; before, the input kept it for itself.
#[test]
fn the_wheel_scrolls_the_body_over_a_multi_line_input() {
    let Some(gui) = interface() else { return };
    let lines = "x\\n".repeat(60);
    let mut s = laid_out(
        &gui,
        &format!(
            r#"{{"type":"notice","title":"T","inputs":[{{"type":"text","key":"k","label":"L","max_length":500,
            "initial":"{lines}","multiline":{{"height":512}}}}]}}"#
        ),
    );
    assert!(ui(&s).multis[0].max_scroll() > 0, "text longer than the input");
    let at = middle(&s, MULTI);
    let before = ui(&s).multis[0].scroll;
    wheel(&mut s, &gui, (at.0, 200.0), -3.0);
    assert_eq!((ui(&s).multis[0].scroll, scroll(&s)), (before, 30.0));
}

/// Buttons under the edge of the body: a click on the visible part of one does not move the body
/// (the button would leave from under the mouse), Tab brings the next one in view 10 px past the edge.
#[test]
fn only_the_keyboard_scrolls_the_body_to_a_component() {
    let Some(gui) = interface() else { return };
    let buttons = vec![r#"{"label":"B"}"#; 40].join(",");
    let mut s = laid_out(
        &gui,
        &format!(
            r#"{{"type":"multi_action","title":"T","body":{{"type":"plain_message","contents":"M"}},"columns":1,
            "actions":[{buttons}]}}"#
        ),
    );
    let bottom = |s: &Screen, id: u32| {
        let p = &ui(s).panel;
        let (l, w) = (p.list.as_ref().expect("body"), p.widgets.iter().find(|w| w.id == id).expect("button"));
        ui(s).at(0, w.y + w.h).1 - (l.y + l.h)
    };
    // First button cut by the lower edge.
    let cut = (GRID..GRID + 40).find(|&id| bottom(&s, id) > 0).expect("a long body");
    let over = bottom(&s, cut);
    assert!(over < 20, "partly visible: {over}");
    let (x, y) = (middle(&s, cut).0, {
        let l = ui(&s).panel.list.as_ref().expect("body");
        (l.y + l.h - 1) as f32
    });
    s.press_at(&gui, (x, y), false, Instant::now(), false);
    assert_eq!((focus(&s), scroll(&s)), (Some(cut), 0.0));
    s.key(&gui, KeyCode::Tab, None, NONE, false);
    assert_eq!((focus(&s), bottom(&s, cut + 1)), (Some(cut + 1), -10));
}

/// A click in a message runs the action under the mouse, Enter the first of the message; the cursor
/// is a hand over it only.
#[test]
fn messages_answer_the_mouse_and_enter() {
    let Some(gui) = interface() else { return };
    let mut s = laid_out(
        &gui,
        &format!(r#"{{"type":"notice","title":"T","body":{{"type":"plain_message","contents":["Say ",{LINK}]}}}}"#),
    );
    let (text, at) = {
        let u = ui(&s);
        let t = &u.texts[0];
        let (x, y) = u.at(t.x, t.y);
        let left = x + t.w / 2 - gui.visual_width(&t.lines[0]) / 2;
        ((left as f32 + 2.0, (y + 8) as f32), (left as f32, (y + 8) as f32))
    };
    let link = (at.0 + rc_text::width(&gui, &ui(&s).texts[0].lines[0][..4]) as f32 + 3.0, at.1);
    assert_eq!((ui(&s).cursor_at(&gui, text), ui(&s).cursor_at(&gui, link)), (None, Some(Cursor::Hand)));
    assert!(ui(&s).style_at(&gui, link).is_some_and(|s| s.hover.is_some()), "tooltip");
    assert!(matches!(s.press_at(&gui, text, false, Instant::now(), false), Outcome::Done));
    let opens = |o: Outcome| matches!(o, Outcome::Run(Some(c), After::Close) if c.value == "https://example.com");
    assert!(opens(s.press_at(&gui, link, false, Instant::now(), false)));
    assert_eq!((focus(&s), s.by_key), (Some(TEXT), false));
    // A dialog shown again after a click keeps its focus, after a key it loses it.
    s.shown_again();
    assert_eq!(focus(&s), Some(TEXT));
    assert!(opens(s.key(&gui, KeyCode::Enter, None, NONE, false)));
    s.shown_again();
    assert_eq!(focus(&s), None);
}

/// In a multi-line input, two clicks close in time select a word even if the mouse moved a little,
/// and the selection then follows the mouse; Shift extends it.
#[test]
fn multi_line_input_clicks_select() {
    let Some(gui) = interface() else { return };
    let mut s = laid_out(
        &gui,
        r#"{"type":"notice","title":"T","inputs":[{"type":"text","key":"k","label":"L","initial":"one two three",
        "max_length":100,"multiline":{"height":60}}]}"#,
    );
    let corner = {
        let (u, m) = (ui(&s), &ui(&s).multis[0]);
        u.at(m.x, m.y)
    };
    let text: Vec<StyledChar> = chars(&gui, &Component::text("one two three"));
    let at = |chars: usize, dx: f32| {
        ((corner.0 + 4) as f32 + rc_text::width(&gui, &text[..chars]) as f32 + dx, (corner.1 + 7) as f32)
    };
    let selected = |s: &Screen| ui(s).multis[0].area.selection();
    let start = Instant::now();
    let after = |ms: u64| start + std::time::Duration::from_millis(ms);
    s.press_at(&gui, at(5, 1.0), false, start, false);
    assert_eq!(focus(&s), Some(MULTI));
    s.press_at(&gui, at(5, 2.0), false, after(200), false);
    assert_eq!(selected(&s), (4, 7), "word under the first click");
    s.motion(&gui, at(9, 1.0), false);
    assert_eq!(selected(&s).1, 9, "the selection follows the mouse");
    // Button up, then a slow click: only the cursor moves. Shift extends from it.
    release(&mut s, &gui);
    s.motion(&gui, at(1, 1.0), false);
    assert_eq!(selected(&s).1, 9, "button up");
    s.press_at(&gui, at(2, 1.0), false, after(1000), false);
    assert_eq!(selected(&s), (2, 2));
    release(&mut s, &gui);
    s.press_at(&gui, at(6, 1.0), true, after(2000), false);
    assert_eq!(selected(&s), (2, 6));
}

fn release(s: &mut Screen, gui: &Gui) {
    let event = WindowEvent::MouseInput {
        device_id: winit::event::DeviceId::dummy(),
        state: ElementState::Released,
        button: MouseButton::Left,
    };
    s.input(&event, None, gui, NONE, false);
}

/// The scroll bar of a multi-line input, outside its frame, follows the mouse; it had to be scrolled
/// with the wheel.
#[test]
fn the_bar_of_a_multi_line_input_follows_the_mouse() {
    let Some(gui) = interface() else { return };
    let lines = "x\\n".repeat(40);
    let mut s = laid_out(
        &gui,
        &format!(
            r#"{{"type":"notice","title":"T","inputs":[{{"type":"text","key":"k","label":"L","max_length":500,
            "initial":"{lines}","multiline":{{"height":60}}}}]}}"#
        ),
    );
    let (x, y, max) = {
        let (u, m) = (ui(&s), &ui(&s).multis[0]);
        let (x, y) = u.at(m.x + m.w, m.y);
        (x as f32 + 3.0, y as f32, f64::from(m.max_scroll()))
    };
    assert!(max > 100.0);
    // Shape of the mouse over the input and its bar.
    let shape = |s: &Screen, at: (f32, f32)| {
        crate::widgets::take_cursor();
        ui(s).multis[0].request_cursor((x as i32 - 3 - ui(s).multis[0].w, y as i32), Some(at));
        crate::widgets::take_cursor()
    };
    assert_eq!(shape(&s, (x, y + 10.0)), Cursor::Hand);
    s.press_at(&gui, (x, y + 10.0), false, Instant::now(), false);
    assert_eq!(shape(&s, (x, y + 10.0)), Cursor::ResizeNs);
    s.motion(&gui, (x, y + 100.0), false);
    assert_eq!(ui(&s).multis[0].scroll, max);
    s.motion(&gui, (x, y - 5.0), false);
    assert_eq!(ui(&s).multis[0].scroll, 0.0);
    s.motion(&gui, (x, y + 9.0), false);
    let partway = ui(&s).multis[0].scroll;
    assert!(partway > 0.0 && partway < max, "{partway}");
    release(&mut s, &gui);
    s.motion(&gui, (x, y + 30.0), false);
    assert_eq!(ui(&s).multis[0].scroll, partway);
    assert_eq!(shape(&s, (x - 20.0, y + 10.0)), Cursor::IBeam);
}

/// The button of the waiting screen answers once active: to a click, to Tab then Enter.
#[test]
fn the_waiting_button_answers_the_keyboard() {
    let click = |s: &mut Waiting| {
        let event = WindowEvent::MouseInput {
            device_id: winit::event::DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        };
        buttons_input(&mut s.panel, &event, Some((10.0, 10.0)), NONE).expect("an input").0
    };
    let enter = |s: &mut Waiting| {
        let mut ev = Vec::new();
        s.panel.key(KeyCode::Tab, NONE, &mut ev);
        s.panel.key(KeyCode::Enter, NONE, &mut ev);
        ev
    };
    let mut w = Waiting::new(false);
    for _ in 0..90 {
        w.tick();
    }
    assert!(w.panel.widgets[0].visible && !w.panel.widgets[0].active);
    assert_eq!((click(&mut w).len(), enter(&mut w).len()), (0, 0));
    for _ in 0..20 {
        w.tick();
    }
    assert!(matches!(enter(&mut w)[..], [Event::Press(_)]));
    assert!(matches!(click(&mut w)[..], [Event::Press(_)]));
}

/// Screen after each action: before, a dialog closed at once for a link or a command that still had to
/// be confirmed, and "Back" could not bring it back.
#[test]
fn actions_lead_to_the_next_screen_like_the_game() {
    let cases = [
        (None, Follow::Next(true)),
        (Some("custom"), Follow::Next(true)),
        (Some("copy_to_clipboard"), Follow::Next(false)),
        (Some("suggest_command"), Follow::Next(false)),
        (Some("run_command"), Follow::Command),
        (Some("open_url"), Follow::Link),
        (Some("show_dialog"), Follow::Replace),
    ];
    for (action, next) in cases {
        assert_eq!(follow(action, false), next, "{action:?}");
    }
    assert_eq!(follow(Some("run_command"), true), Follow::Nothing);
    assert_eq!(follow(Some("open_url"), true), Follow::Link);
    // Command to sign: suggested in the chat only when the dialog closes on the world.
    assert!(suggest_allowed(After::Close, Top::None, true));
    assert!(!suggest_allowed(After::Close, Top::None, false));
    assert!(!suggest_allowed(After::Close, Top::Chat, true));
    assert!(!suggest_allowed(After::Wait, Top::None, true));
    assert!(!suggest_allowed(After::None, Top::None, true));
}

/// The menu a dialog takes the place of comes back when it closes.
#[test]
fn a_menu_comes_back_after_the_dialog() {
    let mut menus = crate::menus::Menus::default();
    assert!(!menus.set_aside() && !menus.is_aside(), "no menu open");
    menus.open(crate::menus::Id::Video, true);
    assert!(menus.set_aside(), "opened with the keyboard");
    assert!(!menus.is_open());
    menus.bring_back();
    assert!(menus.is_open() && !menus.is_aside());
}

/// A suggestion of a dialog opened over the chat is lost, like in the game: the chat comes back with what
/// was being typed. Before, the suggestion replaced it.
#[test]
fn a_suggestion_does_not_replace_the_text_of_the_chat_under_the_dialog() {
    let mut chat = crate::chat::Chat::default();
    chat.open("abc");
    if !without_effect("suggest_command") {
        chat.insert_text("/help", true);
    }
    chat.shown_again();
    assert_eq!(chat.input.as_ref().map(crate::chat::Input::value).as_deref(), Some("abc"));
    for other in ["run_command", "open_url", "copy_to_clipboard", "custom", "show_dialog"] {
        assert!(!without_effect(other), "{other}");
    }
}

/// The warning is a screen like the others: reached with Tab and Enter, its first button has the focus;
/// with the mouse, none has. What was used last on it counts back in the dialog.
#[test]
fn the_warning_opened_with_the_keyboard_starts_focused() {
    let Some(gui) = interface() else { return };
    let chosen = |s: &Screen| s.warning.as_ref().expect("warning").panel.focus;
    let mut s = laid_out(&gui, r#"{"type":"notice","title":"T"}"#);
    s.key(&gui, KeyCode::Tab, None, NONE, false);
    assert_eq!(focus(&s), Some(WARN));
    s.key(&gui, KeyCode::Enter, None, NONE, false);
    assert_eq!(chosen(&s), Some(0));
    s.warning.as_mut().expect("warning").panel.keyboard = false;
    s.warning_back();
    assert!(s.warning.is_none() && !s.last_input_is_keyboard());
    let mut s = laid_out(&gui, r#"{"type":"notice","title":"T"}"#);
    let at = middle(&s, WARN);
    s.press_at(&gui, at, false, Instant::now(), false);
    assert_eq!(chosen(&s), None);
}
