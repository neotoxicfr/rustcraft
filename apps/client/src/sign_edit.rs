//! Sign editor (`docs/specs/special-screens.md` § 5): `open_sign_editor`, four text fields bounded by
//! the width of the sign, live update of the world's sign, sending `sign_update` (lines then face) on
//! close.

use winit::keyboard::{KeyCode, ModifiersState};

use rc_text::StyledChar;

use crate::gui::Gui;
use crate::kept_text::Kept;
use crate::widgets::{Event, Kind, Panel, TextField, Widget};

mod narration;

/// Components of the screen: the lines are 0 to 3, then "Done".
const DONE: u32 = 4;
/// Size of the button.
const DONE_SIZE: (i32, i32) = (150, 20);
/// Height of the header and of the footer, which hold the title and the button in their middle.
const MARGIN: i32 = 33;

pub struct SignEdit {
    pub pos: [i32; 3],
    pub front: bool,
    /// Hanging sign (background, height and place of the lines, max width 60).
    hanging: bool,
    /// Wall sign (background cut to 12 high).
    wall: bool,
    /// Sprite of the background, by wood (`bg/signs/<wood>`, `bg/hanging_signs/<wood>`).
    background: String,
    edited: bool,
    panel: Panel,
    /// Size of the interface the components are placed for.
    laid_out: (i32, i32),
    title: Kept<Vec<StyledChar>>,
}

/// Wood of a sign from the block name (`oak_wall_hanging_sign` → `oak`).
fn wood_of(name: &str) -> String {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    ["_wall_hanging_sign", "_hanging_sign", "_wall_sign", "_sign"]
        .iter()
        .find_map(|s| n.strip_suffix(s))
        .unwrap_or("oak")
        .to_owned()
}

/// Background sprite of the editor of a sign of this wood.
fn background_sprite(wood: &str, hanging: bool) -> String {
    if hanging { format!("bg/hanging_signs/{wood}") } else { format!("bg/signs/{wood}") }
}

/// One line, on the sign itself: no frame, centred, no shadow.
fn line_field(text: &str, color: u32) -> TextField {
    let mut t = TextField::new(Vec::new());
    t.max_len = 384;
    t.bordered = false;
    t.centered = true;
    t.shadow = false;
    t.as_shown = true;
    t.text_color = color;
    t.set_value(text);
    t
}

impl SignEdit {
    fn new(pos: [i32; 3], front: bool, (hanging, wall): (bool, bool), wood: &str, lines: &[String; 4], color: u32) -> SignEdit {
        let line = |(i, l): (usize, &String)| {
            Widget::new(i as u32, Kind::Field(Box::new(line_field(l, color))), 0, 0, 0, 0, Vec::new())
        };
        let done = Widget::button(DONE, 0, 0, DONE_SIZE.0, "");
        let mut panel = Panel::new(lines.iter().enumerate().map(line).chain([done]).collect());
        panel.focus_widget(0);
        let background = background_sprite(wood, hanging);
        let (laid_out, title) = ((0, 0), Kept::default());
        SignEdit { pos, front, hanging, wall, background, edited: false, panel, laid_out, title }
    }

    fn max_width(&self) -> i32 {
        if self.hanging { 60 } else { 90 }
    }

    fn field(&self, i: usize) -> &TextField {
        let Kind::Field(t) = &self.panel.widgets[i].kind else { unreachable!("lines first") };
        t
    }

    fn field_mut(&mut self, i: usize) -> &mut TextField {
        let Kind::Field(t) = &mut self.panel.widgets[i].kind else { unreachable!("lines first") };
        t
    }

    /// The line with the focus.
    fn line(&self) -> Option<usize> {
        self.panel.focus.filter(|&i| i < 4)
    }

    pub fn lines(&self) -> [String; 4] {
        std::array::from_fn(|i| self.field(i).value())
    }

    /// True once if the text changed since the last call.
    pub fn take_edit(&mut self) -> bool {
        std::mem::take(&mut self.edited)
    }

    /// Places the components, once for a size of the interface. A line too long for the sign, that of
    /// a command, has a field as wide as it is, within the screen.
    fn lay_out(&mut self, gui: &Gui) {
        let (w, h) = (gui.width as i32, gui.height as i32);
        if self.laid_out == (w, h) {
            return;
        }
        self.laid_out = (w, h);
        let (row, up) = if self.hanging { (9, 22) } else { (10, 26) };
        let top = h / 2 - 2 * row - up;
        let widths: [i32; 4] = std::array::from_fn(|i| {
            let text = crate::widgets::chars(&self.field(i).value());
            rc_text::width(gui, &text).max(self.max_width()).min(w)
        });
        for (i, width) in widths.into_iter().enumerate() {
            let l = &mut self.panel.widgets[i];
            (l.x, l.y, l.w, l.h) = ((w - width) / 2, top + row * i as i32, width, row);
        }
        let done = &mut self.panel.widgets[4];
        (done.x, done.y) = ((w - DONE_SIZE.0) / 2, h - MARGIN + (MARGIN - DONE_SIZE.1) / 2);
        done.msg = crate::widgets::chars(&crate::widgets::tr(&gui.lang, "gui.done", &[]));
    }

    /// A line without the focus has its cursor at its end and nothing selected.
    fn leave_lines(&mut self) {
        let line = self.line();
        for i in (0..4).filter(|&i| Some(i) != line) {
            let t = self.field_mut(i);
            let end = t.text.len();
            if (t.cursor, t.anchor) != (end, end) {
                t.move_to(end, false);
            }
        }
    }

    /// Click: true if "Done" was pressed.
    pub fn press(&mut self, gui: &Gui, m: (f32, f32), b: u8, shift: bool) -> bool {
        self.lay_out(gui);
        let mut out = Vec::new();
        self.panel.press(m, b, shift, &mut out);
        self.leave_lines();
        out.contains(&Event::Press(DONE))
    }

    /// Mouse moved to `m`, or its button let go: the selection of a line follows it.
    pub(crate) fn drag(&mut self, m: Option<(f32, f32)>) {
        match m {
            Some(m) => self.panel.motion(m, &mut Vec::new()),
            None => self.panel.release(&mut Vec::new()),
        }
    }

    /// Inserts `s` in the line with the focus, unless this makes the line wider and too wide for the
    /// sign: nothing changes then, the selection stays.
    fn insert(&mut self, gui: Option<&Gui>, s: &str) {
        let Some(i) = self.line() else { return };
        let before = self.field(i).clone();
        self.field_mut(i).insert(s);
        if self.field(i).text == before.text {
            return;
        }
        let width = |t: &TextField| match gui {
            Some(g) => rc_text::width(g, &crate::widgets::chars(&t.value())),
            None => approx_width(&t.text),
        };
        let after = width(self.field(i));
        if after > self.max_width() && after > width(&before) {
            *self.field_mut(i) = before;
        } else {
            self.edited = true;
        }
    }

    /// Key: whether the screen closes (Esc, "Done"), and whether the button was pressed. Enter goes to the
    /// next line, the first one after the last; the rest is that of any screen with fields.
    pub fn key(&mut self, gui: Option<&Gui>, k: KeyCode, mods: ModifiersState, text: Option<&str>) -> (bool, bool) {
        let (ctrl, alt) = (mods.control_key(), mods.alt_key());
        if k == KeyCode::Escape {
            return (true, false);
        }
        let line = self.line();
        let mut out = Vec::new();
        match (k, line) {
            (KeyCode::Enter | KeyCode::NumpadEnter, Some(i)) => {
                self.panel.focus_widget((i as u32 + 1) % 4);
            }
            (KeyCode::KeyV, Some(_)) if ctrl && !alt && !mods.shift_key() => {
                self.insert(gui, &rc_text::strip_codes(&crate::widgets::clipboard()));
            }
            _ => {
                let keyboard = self.panel.keyboard;
                self.panel.key(k, mods, &mut out);
                // Only Tab makes the keyboard the last input here, and a line reached by the arrows is edited.
                self.panel.keyboard = keyboard || k == KeyCode::Tab;
                if let Some(i) = self.line() {
                    self.field_mut(i).editing = true;
                }
                self.edited |= out.iter().any(|e| matches!(e, Event::Edit(_)));
                // Character by character, like the game's keystrokes. Ctrl alone types nothing (winit
                // nonetheless returns the letter); AltGr (Ctrl + Alt) gives real characters.
                if line.is_some() && line == self.line() && (alt || !ctrl) {
                    for c in text.unwrap_or("").chars().filter(|&c| rc_text::allowed_chat_char(c)) {
                        self.insert(gui, c.encode_utf8(&mut [0; 4]));
                    }
                }
            }
        }
        self.leave_lines();
        let done = out.contains(&Event::Press(DONE));
        (done, done)
    }

    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, mouse: Option<(f32, f32)>) {
        self.lay_out(gui);
        gui.next_layer();
        crate::widgets::ingame_ui_background(gui);
        let (cx, cy) = (gui.width / 2.0, gui.height / 2.0);
        let (size, shown, corner, scale) = match (self.hanging, self.wall) {
            (true, _) => ((16.0, 16.0), 16.0, (8.0, 16.0), 4.5),
            (false, true) => ((24.0, 26.0), 12.0, (12.0, 13.0), 3.9),
            (false, false) => ((24.0, 26.0), 26.0, (12.0, 13.0), 3.9),
        };
        gui.sprite_stretch(
            &self.background,
            size,
            [0.0, 0.0, size.0, shown],
            [cx - corner.0 * scale, cy - corner.1 * scale, size.0 * scale, shown * scale],
            0xffff_ffff,
        );
        let key = if self.hanging { "hanging_sign.edit" } else { "sign.edit" };
        let title = self.title.get(gui, true, |gui| crate::widgets::chars(&crate::widgets::tr(&gui.lang, key, &[])));
        let x = (gui.width as i32 - rc_text::width(gui, title)) / 2;
        gui.text(q, title, x as f32, 12.0, 0xffff_ffff, true, 0);
        self.panel.draw(gui, q, mouse, 0.0);
    }
}

/// Sign line shown by the editor: in a bidirectional language, reordered and shaped.
pub(crate) fn shown_line(chars: Vec<StyledChar>, bidirectional: bool) -> Vec<StyledChar> {
    if !bidirectional {
        return chars;
    }
    match rc_text::bidi::visual(&chars, true) {
        Some(order) => order.iter().map(|&(c, _)| StyledChar { c, style: Default::default() }).collect(),
        None => chars,
    }
}

/// Approximate width of a line (no font loaded).
fn approx_width(l: &[char]) -> i32 {
    l.iter()
        .map(|c| match c {
            'i' | '!' | ',' | '.' | ':' | ';' | '|' | '\'' => 2,
            'l' | '`' => 3,
            't' | 'I' | '[' | ']' | ' ' => 4,
            'f' | 'k' | '<' | '>' | '(' | ')' | '{' | '}' | '"' | '*' => 5,
            '@' | '~' => 7,
            _ => 6,
        })
        .sum()
}

impl crate::App {
    /// `open_sign_editor` (§ 5): editor if there is a sign at this position.
    pub(crate) fn open_sign_editor(&mut self, pos: [i32; 3], front: bool) {
        let Some(e) = self.block_entities.get(pos) else {
            eprintln!("sign editor: no sign at {pos:?}");
            return;
        };
        let crate::block_entities::Data::Sign(faces) = &e.data else { return };
        let hanging = e.kind == crate::block_entities::Kind::HangingSign;
        let face = &faces[usize::from(!front)];
        let lang = self.renderer.as_ref().map(|r| std::sync::Arc::clone(&r.gui.lang)).unwrap_or_default();
        let lines: [String; 4] = std::array::from_fn(|i| {
            face.messages[i]
                .as_ref()
                .and_then(rc_text::from_nbt)
                .map(|c| rc_text::plain_string(&c, &lang))
                .unwrap_or_default()
        });
        let color = 0xff00_0000
            | if face.glowing {
                crate::block_text::TEXT_COLORS[usize::from(face.color & 15)]
            } else {
                crate::block_text::dark_color(face.color, false)
            };
        let name = self.data.block_of(e.state).map(|b| b.name.clone()).unwrap_or_default();
        let s = SignEdit::new(pos, front, (hanging, e.wall), &wood_of(&name), &lines, color);
        self.open_overlay(crate::special::Overlay::Sign(Box::new(s)));
    }

    /// The editor gives way to another screen: its text goes at once, and again at its closing if
    /// it comes back.
    pub(crate) fn sign_covered(&mut self) {
        if let Some(crate::special::Overlay::Sign(s)) = &self.special.overlay {
            self.sign_close(s);
        }
    }

    /// Closing (Esc, Done, forced): `sign_update`, while the connection is in the world.
    pub(crate) fn sign_close(&self, s: &SignEdit) {
        if self.session.link.names.phase() != rc_data::Phase::Play {
            return;
        }
        let lines = s.lines();
        let pos = rc_proto::BlockPos::new(s.pos[0], s.pos[1], s.pos[2]);
        let link = &self.session.link;
        let _ =
            link.send_raw(link.ids.sign_update, |w| rc_packets::special::write_sign_update(w, pos, &lines, s.front));
    }

    /// Input: text of the world's sign updated right away.
    pub(crate) fn sign_live(&mut self, pos: [i32; 3], front: bool, lines: &[String; 4]) {
        self.block_entities.set_sign_text(pos, front, lines);
    }

    /// Closing if the sign disappeared or if the player is too far: like the game, distance
    /// from the eye to the block's cube, not less than the block interaction range + 4.
    pub(crate) fn sign_tick(&mut self) {
        let Some(crate::special::Overlay::Sign(s)) = &self.special.overlay else { return };
        let gone =
            !self.block_entities.get(s.pos).is_some_and(|e| matches!(e.data, crate::block_entities::Data::Sign(_)));
        let mut eye = self.player.pos;
        eye[1] += self.player.eye_height();
        let range = self.player.attribute("minecraft:block_interaction_range").unwrap_or(4.5);
        if gone || too_far(s.pos, eye, range) {
            self.close_overlay();
        }
    }
}

/// Eye out of reach of block `pos`: squared distance from the eye to the block's unit cube at
/// least equal to (range + 4)².
fn too_far(pos: [i32; 3], eye: [f64; 3], range: f64) -> bool {
    let d2: f64 = (0..3)
        .map(|i| {
            let lo = f64::from(pos[i]);
            (lo - eye[i]).max(eye[i] - (lo + 1.0)).max(0.0).powi(2)
        })
        .sum();
    let max = range + 4.0;
    d2 >= max * max
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Editor of a hanging sign or of a standing one, cursor at the end of its first line.
    pub(crate) fn sign_of(first: &str, hanging: bool) -> SignEdit {
        let lines = [first, "", "", ""].map(str::to_owned);
        SignEdit::new([0; 3], true, (hanging, false), "oak", &lines, 0xff10_2030)
    }

    const NONE: ModifiersState = ModifiersState::empty();

    /// Line with the focus, its cursor and its anchor.
    fn place(s: &SignEdit) -> (usize, usize, usize) {
        let i = s.line().expect("a line");
        (i, s.field(i).cursor, s.field(i).anchor)
    }

    /// The screen takes every key: of those that move the focus only Tab makes the keyboard the last input,
    /// and a line reached by the arrows is edited at once.
    #[test]
    fn a_line_reached_by_the_arrows_is_edited() {
        let mut s = sign_of("a", false);
        s.panel.screen = (300, 200);
        for (i, w) in s.panel.widgets.iter_mut().enumerate() {
            (w.x, w.y, w.w, w.h) = (100, 20 * i as i32, 90, 10);
        }
        s.key(None, KeyCode::ArrowDown, NONE, None);
        s.key(None, KeyCode::KeyB, NONE, Some("b"));
        s.key(None, KeyCode::ArrowLeft, NONE, None);
        assert_eq!((s.lines()[1].as_str(), place(&s), s.panel.typing()), ("b", (1, 0, 0), true));
        s.panel.focus_widget(DONE);
        s.key(None, KeyCode::ArrowUp, NONE, None);
        assert!(!s.panel.keyboard);
        s.key(None, KeyCode::Tab, NONE, None);
        assert!(s.panel.keyboard);
    }

    /// Fields like the others: deletion by word, selection with Shift, cut / paste, AltGr allowed; what
    /// would be too wide is refused entirely and the selection stays.
    #[test]
    fn sign_lines_are_edited_like_any_field() {
        let (ctrl, shift) = (ModifiersState::CONTROL, ModifiersState::SHIFT);
        let mut s = sign_of("hello world", false);
        s.key(None, KeyCode::Backspace, ctrl, None);
        assert_eq!(s.lines()[0], "hello ");
        s.key(None, KeyCode::Home, NONE, None);
        s.key(None, KeyCode::ArrowRight, shift, None);
        s.key(None, KeyCode::ArrowRight, shift, None);
        assert_eq!(place(&s), (0, 2, 0));
        s.key(None, KeyCode::KeyX, ctrl, None);
        assert_eq!((s.lines()[0].as_str(), place(&s)), ("llo ", (0, 0, 0)));
        s.key(None, KeyCode::End, NONE, None);
        s.key(None, KeyCode::KeyV, ctrl, None);
        assert_eq!(s.lines()[0], "llo he");
        // AltGr = Ctrl + Alt: the produced character is typed.
        s.key(None, KeyCode::Digit0, ctrl | ModifiersState::ALT, Some("@"));
        assert_eq!(s.lines()[0], "llo he@");
        // Ctrl + letter outside a shortcut, and Ctrl + Shift + V: nothing is typed.
        s.key(None, KeyCode::KeyB, ctrl, Some("b"));
        s.key(None, KeyCode::KeyV, ctrl | shift, Some("V"));
        assert_eq!(s.lines()[0], "llo he@");
        s.key(None, KeyCode::KeyA, ctrl, Some("a"));
        assert_eq!(place(&s), (0, 7, 0));
        assert!(s.take_edit());
        // Too wide (90 px), in place of the selection.
        crate::widgets::set_clipboard("W".repeat(20));
        s.key(None, KeyCode::KeyV, ctrl, None);
        assert_eq!((s.lines()[0].as_str(), place(&s)), ("llo he@", (0, 7, 0)));
        assert!(!s.take_edit());
        // The codes of a formatted text go whole.
        crate::widgets::set_clipboard("\u{a7}cred".to_owned());
        s.key(None, KeyCode::KeyV, ctrl, None);
        assert_eq!(s.lines()[0], "red");
    }

    /// A line already too wide for the sign still takes what makes it narrower, and nothing more.
    #[test]
    fn a_line_too_wide_can_only_shrink() {
        let mut s = sign_of(&"W".repeat(20), false);
        s.key(None, KeyCode::KeyI, NONE, Some("i"));
        assert_eq!(s.lines()[0].len(), 20);
        s.key(None, KeyCode::Home, NONE, None);
        s.key(None, KeyCode::ArrowRight, ModifiersState::SHIFT, None);
        s.key(None, KeyCode::KeyI, NONE, Some("i"));
        assert_eq!(s.lines()[0], format!("i{}", "W".repeat(19)));
    }

    /// Enter goes round the lines; Down goes from the last one to "Done", which Enter then presses. A
    /// line left has its cursor at its end again.
    #[test]
    fn keys_go_from_line_to_line_and_to_the_button() {
        let mut s = sign_of("ab", false);
        // Placed as on a screen of 320 × 240.
        s.panel.widgets.iter_mut().enumerate().for_each(|(i, w)| (w.x, w.y, w.w, w.h) = (115, 74 + 10 * i as i32, 90, 10));
        s.key(None, KeyCode::Home, NONE, None);
        assert_eq!(place(&s), (0, 0, 0));
        for line in [1, 2, 3, 0] {
            assert_eq!(s.key(None, KeyCode::Enter, NONE, Some("\r")), (false, false));
            assert_eq!(s.line(), Some(line));
        }
        assert_eq!(place(&s), (0, 2, 2), "at its end");
        s.key(None, KeyCode::ArrowUp, NONE, None);
        assert_eq!(s.line(), Some(0), "nothing above");
        for line in [Some(1), Some(2), Some(3), None] {
            s.key(None, KeyCode::ArrowDown, NONE, None);
            assert_eq!(s.line(), line);
        }
        assert_eq!(s.key(None, KeyCode::KeyC, NONE, Some("c")), (false, false));
        assert_eq!(s.lines().concat(), "ab", "nothing typed on the button");
        assert_eq!(s.key(None, KeyCode::Enter, NONE, Some("\r")), (true, true));
        assert_eq!(s.key(None, KeyCode::Escape, NONE, None), (true, false));
    }

    /// 480 × 270: title in the middle of the header, button in that of the footer, lines of 10 px (9 on
    /// a hanging sign) above the middle of the screen; a click in a line places its cursor.
    #[test]
    fn the_editor_is_laid_out_around_the_middle_of_the_screen() {
        let Some(e) = crate::gui::tests_opt::env() else { return };
        let mut gui = crate::gui::tests_opt::gui(&e, crate::gui::tests_opt::ALL);
        gui.begin(1920, 1080);
        assert_eq!((gui.width, gui.height), (480.0, 270.0));
        for (hanging, x, tops) in [(false, 195, [89, 99, 109, 119]), (true, 210, [95, 104, 113, 122])] {
            let mut s = sign_of("WWWW", hanging);
            s.draw(&mut gui, &e.queue, None);
            let at: Vec<_> = s.panel.widgets.iter().map(|w| (w.x, w.y, w.w, w.h)).collect();
            let lines = tops.map(|y| (x, y, 480 - 2 * x, if hanging { 9 } else { 10 }));
            assert_eq!(at, [&lines[..], &[(165, 243, 150, 20)]].concat());
            assert!(!s.press(&gui, (240.0, tops[2] as f32 + 1.0), 0, false));
            assert_eq!(s.line(), Some(2));
            // Another sign: two clicks in a row choose a word.
            let mut s = sign_of("WWWW", hanging);
            s.draw(&mut gui, &e.queue, None);
            assert!(!s.press(&gui, (240.0, tops[0] as f32 + 1.0), 0, false));
            assert_eq!(place(&s), (0, 2, 2), "middle of four equal letters");
            assert!(s.press(&gui, (240.0, 250.0), 0, false));
        }
    }

    /// Micro-bench of a frame of the editor with four lines of text (loaded machine possible). Time
    /// and bytes allocated per frame. Main thread by nature. Without a GPU: skipped.
    /// `cargo test --release -p rc-app bench_sign_editor -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench_sign_editor() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        let lines = ["Welcome to", "the village", "of Rustcraft", "pop. 12"].map(str::to_owned);
        let mut s = SignEdit::new([0; 3], true, (false, false), "oak", &lines, 0xff10_2030);
        let mut once = |gui: &mut Gui| {
            gui.begin(1600, 900);
            s.draw(gui, &e.queue, None);
        };
        (0..200).for_each(|_| once(&mut gui));
        let frames = 10_000;
        let t = std::time::Instant::now();
        (0..frames).for_each(|_| once(&mut gui));
        let per_frame = t.elapsed().as_secs_f64() * 1e6 / f64::from(frames);
        let bytes = crate::debug_sys::allocated_bytes(|| (0..100).for_each(|_| once(&mut gui))) / 100;
        println!("sign editor: {per_frame:>6.2} µs, {bytes:>5} bytes allocated per frame");
    }

    /// Closing: eye at (range + 4) from the block's cube or more.
    #[test]
    fn sign_closes_at_reach_plus_four_from_the_block_box() {
        assert!(!too_far([0, 0, 0], [9.49, 0.5, 0.5], 4.5));
        assert!(too_far([0, 0, 0], [9.5, 0.5, 0.5], 4.5));
        assert!(!too_far([0, 0, 0], [0.5, 9.4, 0.5], 4.5));
        assert!(too_far([0, 0, 0], [-8.5, 0.5, 0.5], 4.5));
    }

    #[test]
    fn bidirectional_language_shows_the_shaped_line() {
        // "لا" (lam, alef): ligature of a single character, measured and targeted by the cursor
        // like the string shown; elsewhere the line stays as is.
        let line = crate::gui::plain("لا");
        let shown: String = shown_line(line.clone(), true).iter().map(|c| c.c).collect();
        assert_eq!(shown, "\u{FEFB}");
        assert_eq!(shown_line(line, false).len(), 2);
        let latin: String = shown_line(crate::gui::plain("abc"), true).iter().map(|c| c.c).collect();
        assert_eq!(latin, "abc");
    }

    #[test]
    fn wood_names() {
        assert_eq!(wood_of("minecraft:dark_oak_wall_hanging_sign"), "dark_oak");
        assert_eq!(wood_of("minecraft:pale_oak_sign"), "pale_oak");
        assert_eq!(wood_of("spruce_wall_sign"), "spruce");
    }
}
