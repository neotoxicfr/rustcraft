//! Mouse in the fields of the operators' block editors.

use super::*;

/// A drag in the command extends its selection, and the suggestions follow its cursor; before, the
/// editors never saw the mouse move.
#[test]
fn op_editor_drag_selects_the_command() {
    let ed = Ed::Command {
        minecart: None,
        mode: 2,
        conditional: false,
        auto: false,
        track: true,
        ready: true,
        output: String::new(),
    };
    let mut s = OpScreen::new([0, 0, 0], ed, vec!["say hello".into()]);
    s.panel = Panel::new(vec![field(1, 0, 50, 300, "say hello", 32500)]);
    s.text_field(1).expect("command field").drawn_as(0, 4, (1..=9).map(|k| 6.0 * k as f32).collect());
    let none = ModifiersState::empty();
    let state = |s: &mut OpScreen| {
        let mirror = s.chat.as_ref().and_then(|c| c.input.as_ref()).map(|i| i.cursor);
        let t = s.text_field(1).expect("command field");
        (t.selection(), t.cursor, mirror)
    };
    s.panel.press((4.0 + 7.0, 60.0), 0, false, &mut Vec::new());
    s.push_chat();
    assert_eq!(state(&mut s), ((1, 1), 1, Some(1)));
    s.motion((4.0 + 25.0, 90.0), none);
    assert_eq!(state(&mut s), ((1, 4), 4, Some(4)));
    s.release(none);
    s.motion((4.0 + 50.0, 60.0), none);
    assert_eq!(state(&mut s).0, (1, 4), "button up");
}
