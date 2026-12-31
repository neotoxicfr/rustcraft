//! Sign editor (`docs/specs/special-screens.md` § 5): `open_sign_editor`, input of the
//! 4 lines bounded by the font width, live update of the world's sign, sending
//! `sign_update` (lines then face) on close.

use winit::keyboard::{KeyCode, ModifiersState};

use rc_text::StyledChar;

use crate::gui::Gui;
use crate::kept_text::Kept;
use crate::special::inside;

mod narration;

pub struct SignEdit {
    pub pos: [i32; 3],
    pub front: bool,
    lines: [Vec<char>; 4],
    line: usize,
    cursor: usize,
    /// Other end of the selection in the current line (= cursor if none).
    anchor: usize,
    /// Hanging sign (background, scale, max width 60).
    hanging: bool,
    /// Wall sign (background cut to 12 high).
    wall: bool,
    /// Sprite of the background, by wood (`bg/signs/<wood>`, `bg/hanging_signs/<wood>`).
    background: String,
    color: u32,
    edited: bool,
    /// "Done" has the focus (Tab): the space bar presses it. Being the only one that can have the
    /// focus, it keeps it until the screen is laid out again.
    done_focused: bool,
    /// The last input is Tab or an arrow, not the mouse.
    keyboard: bool,
    focus_at: std::time::Instant,
    /// Each line as shown (reordered in a bidirectional language) and its width, kept until
    /// the line is edited.
    shown_lines: [Kept<(Vec<StyledChar>, i32)>; 4],
    /// Title of the screen and label of its button.
    labels: Kept<[Vec<StyledChar>; 2]>,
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

impl SignEdit {
    fn max_width(&self) -> i32 {
        if self.hanging { 60 } else { 90 }
    }

    pub fn lines(&self) -> [String; 4] {
        std::array::from_fn(|i| self.lines[i].iter().collect())
    }

    /// True once if the text changed since the last call.
    pub fn take_edit(&mut self) -> bool {
        std::mem::take(&mut self.edited)
    }

    /// Click: true if "Done" was pressed.
    pub fn press(&mut self, gui: &Gui, m: (f32, f32), b: u8) -> bool {
        self.keyboard = false;
        b == 0 && over_done(gui, Some(m))
    }

    /// Screen laid out again: "Done" is new, and has the focus only after Tab or an arrow.
    pub(crate) fn resized(&mut self) {
        self.done_focused = self.keyboard;
        self.focus_at = std::time::Instant::now();
    }

    /// The key `k` presses "Done": space bar, once Tab gave it the focus (Enter changes line).
    pub(crate) fn key_presses_done(&self, k: KeyCode) -> bool {
        self.done_focused && k == KeyCode::Space
    }

    /// Current line replaced (text of the world's sign updated at the next call).
    fn set_line(&mut self, l: Vec<char>) {
        if self.lines[self.line] != l {
            self.lines[self.line] = l;
            self.shown_lines[self.line].forget();
            self.edited = true;
        }
    }

    /// Selection removed from `l` (cursor and anchor at the start); `l` unchanged without a selection.
    fn delete_selection(&mut self, l: &mut Vec<char>) {
        let (a, b) = (self.cursor.min(self.anchor).min(l.len()), self.cursor.max(self.anchor).min(l.len()));
        if a != b {
            l.drain(a..b);
        }
        self.cursor = a;
        self.anchor = a;
    }

    fn selected(&self) -> String {
        let l = &self.lines[self.line];
        let (a, b) = (self.cursor.min(self.anchor).min(l.len()), self.cursor.max(self.anchor).min(l.len()));
        l[a..b].iter().collect()
    }

    /// Insertion like the game: the selection removed first, then the whole refused if the line
    /// exceeds the sign's width; the line then stays intact but the selection is
    /// abandoned, cursor and anchor at the start of the old selection.
    fn insert(&mut self, gui: Option<&Gui>, s: &str) {
        let mut l = self.lines[self.line].clone();
        if self.cursor != self.anchor {
            self.delete_selection(&mut l);
        }
        self.cursor = self.cursor.min(l.len());
        let add: Vec<char> = s.chars().collect();
        l.splice(self.cursor..self.cursor, add.iter().copied());
        let width = match gui {
            Some(g) => rc_text::width(g, &crate::gui::plain(&l.iter().collect::<String>())),
            None => approx_width(&l),
        };
        // 384 characters: limit of the `sign_update` packet (never reached under the width).
        if l.len() <= 384 && width <= self.max_width() {
            self.cursor = (self.cursor + add.len()).min(l.len());
            self.anchor = self.cursor;
            self.set_line(l);
        }
    }

    /// Deletion of `count` characters (or up to the word) from the cursor, or of the selection.
    fn remove(&mut self, count: i32, word: bool) {
        let mut l = self.lines[self.line].clone();
        if l.is_empty() {
            return;
        }
        if self.cursor != self.anchor {
            self.delete_selection(&mut l);
        } else {
            let other = if word {
                crate::widgets::word_pos(&l, self.cursor, count)
            } else {
                (self.cursor as i64 + i64::from(count)).clamp(0, l.len() as i64) as usize
            };
            let (a, b) = (other.min(self.cursor), other.max(self.cursor).min(l.len()));
            l.drain(a..b);
            if count < 0 {
                self.cursor = a;
                self.anchor = a;
            }
        }
        self.set_line(l);
    }

    fn move_to(&mut self, to: usize, selecting: bool) {
        self.cursor = to.min(self.lines[self.line].len());
        if !selecting {
            self.anchor = self.cursor;
        }
    }

    /// Key: true if the screen must close (Esc, "Done" pressed). Up / Down / Enter change line, Tab
    /// gives the focus to "Done"; the rest follows the game's input helper: select all, copy, paste, cut
    /// (Ctrl alone), deletion and movement by character or by word (Ctrl), Shift selects.
    pub fn key(&mut self, gui: Option<&Gui>, k: KeyCode, mods: ModifiersState, text: Option<&str>) -> bool {
        let (ctrl, shift) = (mods.control_key(), mods.shift_key());
        let shortcut = ctrl && !shift && !mods.alt_key();
        let n = self.lines[self.line].len();
        // Its input takes every other key.
        self.keyboard |= k == KeyCode::Tab;
        match k {
            KeyCode::Escape => return true,
            _ if self.key_presses_done(k) => return true,
            KeyCode::Tab => self.done_focused = true,
            KeyCode::ArrowUp => {
                self.line = (self.line + 3) % 4;
                self.move_to(usize::MAX, false);
            }
            KeyCode::ArrowDown | KeyCode::Enter | KeyCode::NumpadEnter => {
                self.line = (self.line + 1) % 4;
                self.move_to(usize::MAX, false);
            }
            KeyCode::KeyA if shortcut => {
                self.anchor = 0;
                self.cursor = n;
            }
            KeyCode::KeyC if shortcut => crate::widgets::set_clipboard(self.selected()),
            KeyCode::KeyV if shortcut => {
                let clip = rc_text::strip_codes(&crate::widgets::clipboard()).replace('\r', "");
                self.insert(gui, &clip);
                self.anchor = self.cursor;
            }
            KeyCode::KeyX if shortcut => {
                crate::widgets::set_clipboard(self.selected());
                let mut l = self.lines[self.line].clone();
                self.delete_selection(&mut l);
                self.set_line(l);
            }
            KeyCode::Backspace => self.remove(-1, ctrl),
            KeyCode::Delete => self.remove(1, ctrl),
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let dir = if k == KeyCode::ArrowLeft { -1 } else { 1 };
                let to = if ctrl {
                    crate::widgets::word_pos(&self.lines[self.line], self.cursor, dir)
                } else {
                    (self.cursor as i64 + i64::from(dir)).clamp(0, n as i64) as usize
                };
                self.move_to(to, shift);
            }
            KeyCode::Home => self.move_to(0, shift),
            KeyCode::End => self.move_to(n, shift),
            // Ctrl alone types nothing (winit nonetheless returns the letter without Ctrl: Ctrl+B gives "b").
            _ if ctrl && !mods.alt_key() => {}
            _ => {
                // Character by character, like the game's keystrokes (`§`, C0 controls and DEL
                // refused, C1 controls kept); AltGr (Ctrl + Alt) gives real characters, allowed.
                for c in text.unwrap_or("").chars().filter(|&c| rc_text::allowed_chat_char(c)) {
                    self.insert(gui, &c.to_string());
                }
            }
        }
        false
    }

    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, mouse: Option<(f32, f32)>) {
        let blink = (self.focus_at.elapsed().as_millis() / 300).is_multiple_of(2);
        // `=0`: title, button label and lines rebuilt on every frame (old path).
        let keep = rc_data::opt_switch!("RUSTCRAFT_OPT_SIGN_EDITOR_CACHE");
        self.draw_frame(gui, q, mouse, blink, keep);
    }

    /// Frame with the cursor shown (`blink`) or not. `keep`: title, button label and lines as
    /// shown are kept between frames; otherwise translated, converted and measured again on
    /// every frame (old path).
    pub(crate) fn draw_frame(
        &mut self,
        gui: &mut Gui,
        q: &wgpu::Queue,
        mouse: Option<(f32, f32)>,
        blink: bool,
        keep: bool,
    ) {
        gui.next_layer();
        crate::widgets::ingame_ui_background(gui);
        let w = gui.width as i32;
        let title_key = if self.hanging { "hanging_sign.edit" } else { "sign.edit" };
        let [title, done] = self.labels.get(gui, keep, |gui| {
            [title_key, "gui.done"].map(|key| crate::widgets::chars(&crate::widgets::tr(&gui.lang, key, &[])))
        });
        // "Done" button.
        let [bx, by, bw, bh] = done_rect(gui);
        let hovered = over_done(gui, mouse);
        crate::widgets::button_cursor(hovered, true);
        let sprite = if hovered || self.done_focused { "widget/button_highlighted" } else { "widget/button" };
        gui.sprite(sprite, bx as f32, by as f32, bw as f32, bh as f32, 0xffff_ffff);
        crate::widgets::scrolling_text(gui, q, done, bx + 2, by, bx + bw - 2, by + bh, 0xffff_ffff, 0.0);
        crate::widgets::centered(gui, q, title, w / 2, 40, 0xffff_ffff);
        let cx = w as f32 / 2.0;
        // Middle of the four lines on screen, height of a line, scale of the text.
        let (y0, line_h, scale) = if self.hanging {
            let s = 4.5;
            gui.sprite_stretch(
                &self.background,
                (16.0, 16.0),
                [0.0, 0.0, 16.0, 16.0],
                [cx - 8.0 * s, 125.0 - 13.0 - 8.0 * s, 16.0 * s, 16.0 * s],
                0xffff_ffff,
            );
            (125.0, 9, 1.0)
        } else {
            let s = 3.9;
            let hh = if self.wall { 12.0 } else { 26.0 };
            gui.sprite_stretch(
                &self.background,
                (24.0, 26.0),
                [0.0, 0.0, 24.0, hh],
                [cx - 12.0 * s, 90.0 + 27.0 - 13.0 * s, 24.0 * s, hh * s],
                0xffff_ffff,
            );
            (90.0, 10, 0.976_562_8)
        };
        // The text is laid out in whole units around the middle of the sign, then scaled and put
        // at its place.
        let on_screen = |x: i32, y: i32| (cx + x as f32 * scale, y0 + y as f32 * scale);
        let row_y = |row: usize| row as i32 * line_h - 2 * line_h;
        let cursor_y = row_y(self.line);
        let mut caret = (0, 0);
        let mark = gui.mark();
        for i in 0..4 {
            let line = &self.lines[i];
            let (chars, width) = self.shown_lines[i].get(gui, keep, |gui| {
                let s: String = line.iter().collect();
                let chars = shown_line(crate::gui::plain(&s), gui.lang.bidirectional);
                let width = rc_text::width(gui, &chars);
                (chars, width)
            });
            gui.text_string(q, chars, (-(width / 2)) as f32, row_y(i) as f32, self.color, false);
            // Cursor past the end of the line as shown.
            if i == self.line && self.cursor >= chars.len() {
                caret = (width - width / 2, cursor_y);
                if blink {
                    gui.text(q, &crate::gui::plain("_"), caret.0 as f32, cursor_y as f32, self.color, false, 0);
                }
            }
        }
        // Cursor within the line and selection: placed on the line as typed, even where the line
        // is shown in another order, like the game.
        let (raw, anchor) = (&self.lines[self.line], self.anchor);
        let (inserting, selecting) = (self.cursor < raw.len(), anchor != self.cursor);
        if inserting || selecting {
            let typed = crate::gui::plain(&raw.iter().collect::<String>());
            let middle = rc_text::width(gui, &typed) / 2;
            let x_at = |gui: &Gui, k: usize| rc_text::width(gui, &typed[..k.min(typed.len())]) - middle;
            let (at_cursor, at_anchor) = (x_at(gui, self.cursor), x_at(gui, anchor));
            if inserting {
                caret = (at_cursor, cursor_y);
                if blink {
                    let (x, y) = (at_cursor as f32, cursor_y as f32);
                    gui.fill(x, y - 1.0, x + 1.0, y + line_h as f32, 0xff00_0000 | self.color);
                }
            }
            gui.transform_since(mark, [scale, 0.0, 0.0, scale, cx, y0]);
            if selecting {
                let (x0, y0) = on_screen(at_cursor.min(at_anchor), cursor_y);
                let (x1, y1) = on_screen(at_cursor.max(at_anchor), cursor_y + line_h);
                gui.text_highlight(x0, y0, x1, y1, true);
            }
        } else {
            gui.transform_since(mark, [scale, 0.0, 0.0, scale, cx, y0]);
        }
        let (x, y) = on_screen(caret.0, caret.1);
        crate::ime::field_cursor(x as i32, y as i32, line_h);
    }
}

/// "Done" button: x, y, width, height.
fn done_rect(gui: &Gui) -> [i32; 4] {
    [gui.width as i32 / 2 - 100, gui.height as i32 / 4 + 144, 200, 20]
}

fn over_done(gui: &Gui, mouse: Option<(f32, f32)>) -> bool {
    let [x, y, w, h] = done_rect(gui);
    inside(mouse, x, y, w, h)
}

/// Sign line shown by the editor: in a bidirectional language, the game replaces it
/// by its formatted and reordered form (a string), which it centers and measures as is;
/// drawing a string then reorders it once more (`text_string`), like the game.
fn shown_line(chars: Vec<StyledChar>, bidirectional: bool) -> Vec<StyledChar> {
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
        let lines: [Vec<char>; 4] = std::array::from_fn(|i| {
            face.messages[i]
                .as_ref()
                .and_then(rc_text::from_nbt)
                .map(|c| rc_text::plain_string(&c, &lang))
                .unwrap_or_default()
                .chars()
                .collect()
        });
        let color = 0xff00_0000
            | if face.glowing {
                crate::block_text::TEXT_COLORS[usize::from(face.color & 15)]
            } else {
                crate::block_text::dark_color(face.color, false)
            };
        let name = self.data.block_of(e.state).map(|b| b.name.clone()).unwrap_or_default();
        let s = SignEdit {
            pos,
            front,
            cursor: lines[0].len(),
            anchor: lines[0].len(),
            lines,
            line: 0,
            hanging,
            wall: e.wall,
            background: background_sprite(&wood_of(&name), hanging),
            color,
            edited: false,
            done_focused: false,
            keyboard: false,
            focus_at: std::time::Instant::now(),
            shown_lines: Default::default(),
            labels: Kept::default(),
        };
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
        SignEdit { hanging, background: background_sprite("oak", hanging), ..sign(first) }
    }

    fn sign(first: &str) -> SignEdit {
        let lines: [Vec<char>; 4] = std::array::from_fn(|i| if i == 0 { first.chars().collect() } else { Vec::new() });
        let n = lines[0].len();
        SignEdit {
            pos: [0; 3],
            front: true,
            lines,
            line: 0,
            cursor: n,
            anchor: n,
            hanging: false,
            wall: false,
            background: background_sprite("oak", false),
            color: 0xff10_2030,
            edited: false,
            done_focused: false,
            keyboard: false,
            focus_at: std::time::Instant::now(),
            shown_lines: Default::default(),
            labels: Kept::default(),
        }
    }

    /// Game input helper: deletion by word, selection with Shift, cut / paste, AltGr allowed,
    /// pasting that is too wide refused entirely.
    #[test]
    fn sign_line_edits_like_the_game_text_helper() {
        let (none, ctrl, shift) = (ModifiersState::empty(), ModifiersState::CONTROL, ModifiersState::SHIFT);
        let mut s = sign("hello world");
        s.key(None, KeyCode::Backspace, ctrl, None);
        assert_eq!(s.lines()[0], "hello ");
        s.key(None, KeyCode::Home, none, None);
        s.key(None, KeyCode::ArrowRight, shift, None);
        s.key(None, KeyCode::ArrowRight, shift, None);
        assert_eq!((s.cursor, s.anchor), (2, 0));
        s.key(None, KeyCode::KeyX, ctrl, None);
        assert_eq!((s.lines()[0].as_str(), s.cursor), ("llo ", 0));
        s.key(None, KeyCode::End, none, None);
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
        assert_eq!((s.cursor, s.anchor), (7, 0));
        // Pasting that is too wide (90 px) in place of the selection: nothing is changed, the selection
        // is brought back to its start.
        crate::widgets::set_clipboard("W".repeat(20));
        s.key(None, KeyCode::KeyV, ctrl, None);
        assert_eq!((s.lines()[0].as_str(), s.cursor, s.anchor), ("llo he@", 0, 0));
        s.key(None, KeyCode::ArrowDown, none, None);
        assert_eq!((s.line, s.cursor, s.anchor), (1, 0, 0));
        assert!(s.take_edit());
    }

    /// Editor drawn with its title, button label and lines kept between frames, against all of
    /// them redone on every frame: layers equal to the byte while typing (Latin and Arabic),
    /// moving the cursor, selecting, deleting and changing line, with the cursor shown or not,
    /// in a bidirectional language (lines reordered, from step 12) and with other fonts (from
    /// step 20). Each step is drawn twice. Without an installed game or a GPU: skipped
    /// (`RUSTCRAFT_OPT_REQUIRE=1`: failure).
    #[test]
    fn kept_lines_draw_the_layers_of_redone_lines() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let (none, shift, ctrl) = (ModifiersState::empty(), ModifiersState::SHIFT, ModifiersState::CONTROL);
        let typed = |text: &'static str| (KeyCode::KeyA, none, Some(text));
        let steps = [
            typed("!"),
            (KeyCode::ArrowLeft, shift, None),
            (KeyCode::ArrowLeft, shift, None),
            (KeyCode::ArrowDown, none, None),
            typed("W"),
            typed("i"),
            typed("d"),
            typed("e"),
            (KeyCode::Home, none, None),
            (KeyCode::ArrowRight, shift, None),
            (KeyCode::ArrowDown, none, None),
            typed("ل"),
            typed("ا"),
            typed(" "),
            typed("a"),
            typed("b"),
            (KeyCode::ArrowLeft, none, None),
            (KeyCode::ArrowLeft, shift, None),
            (KeyCode::ArrowUp, none, None),
            (KeyCode::Backspace, ctrl, None),
            typed("x"),
            (KeyCode::ArrowUp, none, None),
            (KeyCode::End, none, None),
            (KeyCode::Backspace, none, None),
            (KeyCode::ArrowDown, none, None),
            (KeyCode::ArrowDown, none, None),
            (KeyCode::ArrowDown, none, None),
            typed("z"),
        ];
        let mut paths = [false, true].map(|keep| (keep, sign("Hello sign"), tests_opt::gui(&e, tests_opt::ALL)));
        let base = e.assets.read("assets/minecraft/lang/en_us.json").unwrap_or_default();
        let mut seen = hashbrown::HashSet::new();
        for (n, (key, mods, text)) in steps.iter().copied().enumerate() {
            for (_, sign, gui) in &mut paths {
                match n {
                    12 => {
                        let mut lang = rc_text::Lang::load(&base, Some(r#"{"sign.edit": "تعديل", "gui.done": "تم"}"#.as_bytes()), None);
                        lang.bidirectional = true;
                        gui.lang = std::sync::Arc::new(lang);
                    }
                    20 => {
                        let opts = rc_assets::font::FontOptions { uniform: true, jp: false };
                        let load = |id: &&str| ((*id).to_owned(), rc_assets::font::Font::load(&e.assets, id, opts));
                        gui.set_fonts(crate::resources::FONT_IDS.iter().map(load).collect());
                    }
                    _ => {}
                }
                sign.key(Some(gui), key, mods, text);
            }
            for blink in [true, false] {
                let mut layers = Vec::new();
                for (keep, sign, gui) in &mut paths {
                    gui.begin(1600, 900);
                    sign.draw_frame(gui, &e.queue, None, blink, *keep);
                    layers.push(tests_opt::layer_bytes(gui));
                }
                let first = layers[0].iter().zip(&layers[1]).position(|(a, b)| a != b);
                assert!(
                    layers[0].len() == layers[1].len() && first.is_none(),
                    "step {n}, cursor shown {blink}: layers differ (byte {first:?})"
                );
                seen.insert(layers.swap_remove(0));
            }
        }
        assert!(seen.len() > 35, "only {} distinct frames in {} steps", seen.len(), steps.len());
        assert_eq!(paths[0].1.lines(), paths[1].1.lines());
        assert_eq!(paths[1].1.lines(), ["Hello sign", "x", "لا ab", "z"].map(str::to_owned));
    }

    /// Micro-bench of a frame of the editor with four lines of text (loaded machine possible):
    /// title, button label and lines redone on every frame against kept. Time and bytes
    /// allocated per frame. Main thread by nature. Without a GPU: skipped.
    /// `cargo test --release -p rc-app bench_sign_editor -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench_sign_editor() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        for pass in 0..2 {
            for (name, keep) in [("redone", false), ("kept", true)] {
                let mut s = sign("Welcome to");
                for (i, text) in ["the village", "of Rustcraft", "pop. 12"].into_iter().enumerate() {
                    s.lines[i + 1] = text.chars().collect();
                }
                let mut once = |gui: &mut Gui| {
                    gui.begin(1600, 900);
                    s.draw_frame(gui, &e.queue, None, true, keep);
                };
                (0..200).for_each(|_| once(&mut gui));
                let frames = 10_000;
                let t = std::time::Instant::now();
                (0..frames).for_each(|_| once(&mut gui));
                let per_frame = t.elapsed().as_secs_f64() * 1e6 / f64::from(frames);
                let bytes = crate::debug_sys::allocated_bytes(|| (0..100).for_each(|_| once(&mut gui))) / 100;
                println!("sign editor, pass {pass}, texts {name:<6}: {per_frame:>6.2} µs, {bytes:>5} bytes allocated per frame");
            }
        }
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
