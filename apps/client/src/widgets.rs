//! Common interface components (`docs/specs/option-menus.md` § 1): atlas nine-slices,
//! button, cycle button, slider, checkbox, text field, section title, tooltip,
//! scrolling list, scrolling centred text, focus and keyboard navigation, screen backgrounds.
//!
//! A [`Panel`] carries the components of a screen: it receives mouse and keyboard, hands
//! [`Event`]s back to the owning screen and counts the clicks to sound.

use std::time::Instant;

use rc_text::StyledChar;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::gui::Gui;

mod narration;
mod tabs;
pub(crate) use narration::{Extra, Say, text_of};
pub(crate) use tabs::{TABS, TabFocus};

/// Interface click sound ("ui" category, volume 0.25, unpositioned).
pub const CLICK_SOUND: &str = "minecraft:ui.button.click";

/// Translated text, arguments in plain text.
pub fn tr(lang: &rc_text::Lang, key: &str, args: &[String]) -> String {
    if rc_data::opt_switch!("RUSTCRAFT_OPT_TRANSLATE_PLAIN") {
        return rc_text::translate_plain(lang, key, args);
    }
    tr_through_component(lang, key, args)
}

/// [`tr`] before `RUSTCRAFT_OPT_TRANSLATE_PLAIN`: a translatable component built with copies of
/// the arguments, flattened, its segments joined.
fn tr_through_component(lang: &rc_text::Lang, key: &str, args: &[String]) -> String {
    let c = rc_text::Component::translate(key, args.iter().map(|a| rc_text::Arg::Text(a.clone())).collect());
    rc_text::flatten(&c, lang).iter().map(|s| s.text.as_str()).collect()
}

/// Label lines of a checkbox `max` wide: two lines at most; when more remain, the second is cut
/// to leave room for a plain "..." and ends with dots in `dots` style.
pub fn checkbox_lines(m: &dyn rc_text::Metrics, msg: &[StyledChar], max: i32, dots: &rc_text::CharStyle) -> Vec<Vec<StyledChar>> {
    let mut lines = rc_text::wrap(m, msg, max as f32);
    if lines.len() > 2 {
        lines.truncate(2);
        let plain = rc_text::width(m, &chars("..."));
        let last = &mut lines[1];
        let keep = rc_text::fit(m, last, rc_text::width(m, last) - plain);
        last.truncate(keep);
        last.extend((0..3).map(|_| StyledChar { c: '.', style: dots.clone() }));
    }
    lines
}

/// Top of a checkbox's label lines: centred on the box in integer halves (one line 4 px below
/// the box top, two lines 1 px above it).
fn checkbox_text_top(y: i32, lines: usize) -> i32 {
    y + 17 / 2 - (9 * lines as i32) / 2
}

/// Styled characters of a text (§ codes included).
pub fn chars(s: &str) -> Vec<StyledChar> {
    crate::gui::plain(s)
}

/// Bold underlined text (section titles), written into `out` (emptied first).
fn underlined_bold(s: &[StyledChar], out: &mut Vec<StyledChar>) {
    out.clear();
    out.extend(s.iter().map(|c| {
        let mut c = c.clone();
        c.style.bold = true;
        c.style.underlined = true;
        c
    }));
}

thread_local! {
    /// Buffers of the drawing reused from one frame to the next: the sprite name of a sprite
    /// button's state, the bold underlined copy of a section title.
    static SPRITE_STATE_NAME: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static TITLE_CHARS: std::cell::RefCell<Vec<StyledChar>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Double clicks of a screen: less than 250 ms after the last click the screen took, of the same
/// button. Neither the place of the clicks nor what they fell on counts; a click nothing took is not
/// remembered.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ClickTimer(Option<(Instant, u8)>);

impl ClickTimer {
    pub(crate) fn double(self, now: Instant, button: u8) -> bool {
        self.0.is_some_and(|(t, b)| b == button && now.saturating_duration_since(t).as_millis() < 250)
    }

    /// The screen took the click of `button` made at `now`.
    pub(crate) fn accept(&mut self, now: Instant, button: u8) {
        self.0 = Some((now, button));
    }
}

/// Text of a field, its colours, and the styled characters built from both.
type StyledText = (Vec<char>, Option<Vec<u32>>, Vec<StyledChar>);

/// Text field (§ 1.7).
#[derive(Debug, Clone, PartialEq)]
pub struct TextField {
    pub text: Vec<char>,
    pub cursor: usize,
    /// Other end of the selection (= cursor if none).
    pub anchor: usize,
    /// First visible character, kept from one draw to the next ([`scroll_to`]).
    offset: std::cell::Cell<usize>,
    /// Places given to the caret and to the anchor since the last draw, in order: each one scrolls
    /// the field, at the next draw, where the widths of the characters are known.
    pending_scroll: std::cell::RefCell<Vec<usize>>,
    pub max_len: usize,
    pub hint: Vec<StyledChar>,
    pub editable: bool,
    pub bordered: bool,
    /// Colour of the editable text (red for an invalid input).
    pub text_color: u32,
    /// Colour of the text when the field is not editable.
    pub uneditable_color: u32,
    /// Selection highlight with colour inversion (false: blue addition only).
    pub invert_highlight: bool,
    focus_at: Option<Instant>,
    /// In a [`Panel`], the field with the focus takes the keys. False when the arrows brought the
    /// focus: it is only highlighted, until Enter, Space or a click.
    pub(crate) editing: bool,
    /// Space has just started the edition: the character it types is not written.
    ignore_space: bool,
    /// RGB colour per character (parsed command) and ghost suggestion text.
    pub colors: Option<Vec<u32>>,
    pub ghost: Option<String>,
    /// Text centred in the frame (signing title of a book).
    pub centered: bool,
    /// Drop shadow of the text (true by default).
    pub shadow: bool,
    /// In a bidirectional language, the text is shown in its reading order (lines of a sign), what is
    /// before the cursor apart from what is after it.
    pub(crate) as_shown: bool,
    /// Part displayed at the last draw: first character, abscissa of the text from the edge
    /// of the frame, cumulated widths (unrounded) of the following characters; used for the click.
    drawn: std::cell::RefCell<(usize, i32, Vec<f32>)>,
    /// Styled characters of the last draw and the text and colours they were built from: built
    /// again only when one of these changes, not on every frame.
    styled: std::cell::RefCell<StyledText>,
}

impl Default for TextField {
    fn default() -> Self {
        TextField::new(Vec::new())
    }
}

impl TextField {
    pub fn new(hint: Vec<StyledChar>) -> TextField {
        TextField {
            text: Vec::new(),
            cursor: 0,
            anchor: 0,
            offset: Default::default(),
            pending_scroll: Default::default(),
            max_len: 32,
            hint,
            editable: true,
            bordered: true,
            text_color: 0xffe0_e0e0,
            uneditable_color: 0xff70_7070,
            invert_highlight: true,
            focus_at: None,
            editing: true,
            ignore_space: false,
            colors: None,
            ghost: None,
            centered: false,
            shadow: true,
            as_shown: false,
            drawn: Default::default(),
            styled: Default::default(),
        }
    }

    /// Character aimed at by a click at `dx` pixels from the left edge of the frame, like the game: number
    /// of displayed characters whose cumulated width fits in the gap to the start of the text
    /// (bounded by the useful width `inner`), after the first displayed character.
    fn index_at(&self, dx: i32, inner: i32) -> usize {
        let d = self.drawn.borrow();
        let room = (dx - d.1).min(inner) as f32;
        (d.0 + d.2.iter().take_while(|&&w| w <= room).count()).min(self.text.len())
    }

    /// Click in the field (`dx` from the left edge of the frame, `w` wide): cursor placed, Shift
    /// extends the selection, double click selects the word.
    pub(crate) fn click(&mut self, dx: i32, w: i32, shift: bool, double: bool) {
        let k = self.index_at(dx, inner_width(self, w));
        if double {
            let (a, b) = (word_pos(&self.text, k, -1), word_pos(&self.text, k, 1));
            self.move_to(a, false);
            self.move_to(b, true);
        } else {
            self.move_to(k, shift);
        }
    }

    /// Mouse moved with the button held since a click in the field: the cursor follows it, even out
    /// of the frame, the other end of the selection stays.
    pub(crate) fn drag(&mut self, dx: i32, w: i32) {
        self.move_to(self.index_at(dx, inner_width(self, w)), true);
    }

    /// Part displayed at the last draw, without a draw: first character, abscissa of the text from
    /// the edge of the frame, cumulated widths.
    #[cfg(test)]
    pub(crate) fn drawn_as(&self, first: usize, dx: i32, widths: Vec<f32>) {
        *self.drawn.borrow_mut() = (first, dx, widths);
    }

    /// The caret or the anchor is placed on `pos`: the next draw scrolls there.
    fn scroll(&mut self, pos: usize) {
        self.pending_scroll.get_mut().push(pos);
    }

    /// First visible character once the places given since the last draw are taken into account;
    /// `all`: the styled characters of the whole text, `inner`: the useful width.
    fn scrolled(&self, m: &dyn rc_text::Metrics, all: &[StyledChar], inner: i32) -> usize {
        let mut start = self.offset.get().min(all.len());
        for pos in self.pending_scroll.borrow_mut().drain(..) {
            scroll_to(all.len(), |i| advance(m, &all[i]), &mut start, pos.min(all.len()), inner);
        }
        self.offset.set(start);
        start
    }

    pub fn value(&self) -> String {
        self.text.iter().collect()
    }

    pub(crate) fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    fn delete_selection(&mut self) -> bool {
        let (a, b) = self.selection();
        if a == b {
            return false;
        }
        self.text.drain(a..b);
        self.cursor = a;
        self.anchor = a;
        true
    }

    /// Value imposed like the game: no filter, cut at `max_len` UTF-16 units, cursor at
    /// the end (a surrogate pair cut in two is removed whole).
    pub(crate) fn set_value(&mut self, s: &str) {
        let mut t: Vec<char> = s.chars().collect();
        crate::book::truncate_u16(&mut t, self.max_len);
        let n = t.len();
        self.replace(t, n);
    }

    /// Text replaced as given, cursor at `cursor`, nothing selected.
    pub(crate) fn replace(&mut self, text: Vec<char>, cursor: usize) {
        self.text = text;
        self.pending_scroll.get_mut().clear();
        self.scroll(self.text.len());
        self.move_to(self.text.len(), false);
        if cursor < self.text.len() {
            self.move_to(cursor, false);
        }
    }

    /// The screen made its field again with the text of the old one: its end shown, cursor there.
    pub(crate) fn made_again(&mut self) {
        self.offset.set(0);
        let text = std::mem::take(&mut self.text);
        let end = text.len();
        self.replace(text, end);
    }

    /// First character shown at the next draw in `inner` px, 6 px a character.
    #[cfg(test)]
    pub(crate) fn first_shown(&self, inner: i32) -> usize {
        struct Six;
        impl rc_text::Metrics for Six {
            fn advance(&self, _: &str, _: char) -> (f32, f32) {
                (6.0, 1.0)
            }
        }
        self.scrolled(&Six, &chars(&self.value()), inner)
    }

    /// Input like the game: `§`, characters below space and DEL removed; length counted
    /// in UTF-16 units, without cutting a character outside the basic plane.
    pub(crate) fn insert(&mut self, s: &str) {
        self.delete_selection();
        let mut len = crate::book::u16_len(&self.text);
        for c in s.chars().filter(|&c| rc_text::allowed_chat_char(c)) {
            len += c.len_utf16();
            if len > self.max_len {
                break;
            }
            self.text.insert(self.cursor, c);
            self.cursor += 1;
        }
        self.move_to(self.cursor, false);
    }

    /// Start of the word before / after `from` (Ctrl + arrows, Ctrl + delete).
    fn word(&self, from: usize, dir: i32) -> usize {
        word_pos(&self.text, from, dir)
    }

    pub(crate) fn move_to(&mut self, to: usize, extend: bool) {
        self.cursor = to.min(self.text.len());
        self.scroll(self.cursor);
        if !extend {
            self.anchor = self.cursor;
            self.scroll(self.cursor);
        }
    }

    /// Everything selected from the end of the text: the anchor, placed last, scrolls the field back
    /// to its start.
    pub(crate) fn select_all(&mut self) {
        self.move_to(self.text.len(), false);
        self.anchor = 0;
        self.scroll(0);
    }

    /// Key with focus; true if the text changed.
    pub(crate) fn key(&mut self, k: KeyCode, mods: ModifiersState) -> (bool, bool) {
        let (ctrl, shift) = (mods.control_key(), mods.shift_key());
        // Select all, copy, paste, cut: Ctrl alone (neither Shift nor Alt), like the game.
        let shortcut = ctrl && !shift && !mods.alt_key();
        let n = self.text.len();
        let before = self.text.clone();
        let mut used = true;
        match k {
            KeyCode::Backspace | KeyCode::Delete if self.editable => {
                if self.delete_selection() {
                    self.move_to(self.cursor, false);
                } else {
                    let dir = if k == KeyCode::Backspace { -1 } else { 1 };
                    let to = if ctrl {
                        self.word(self.cursor, dir)
                    } else if dir < 0 {
                        self.cursor.saturating_sub(1)
                    } else {
                        (self.cursor + 1).min(n)
                    };
                    let (a, b) = (to.min(self.cursor), to.max(self.cursor));
                    if a != b {
                        self.text.drain(a..b);
                        self.scroll(a);
                        self.move_to(a, false);
                    }
                }
            }
            KeyCode::Home => self.move_to(0, shift),
            KeyCode::End => self.move_to(n, shift),
            KeyCode::ArrowLeft => {
                let to = if ctrl { self.word(self.cursor, -1) } else { self.cursor.saturating_sub(1) };
                self.move_to(to, shift);
            }
            KeyCode::ArrowRight => {
                let to = if ctrl { self.word(self.cursor, 1) } else { self.cursor + 1 };
                self.move_to(to, shift);
            }
            KeyCode::KeyA if shortcut => self.select_all(),
            KeyCode::KeyC | KeyCode::KeyX if shortcut => {
                let (a, b) = self.selection();
                set_clipboard(self.text[a..b].iter().collect());
                if k == KeyCode::KeyX && self.editable {
                    self.delete_selection();
                    self.move_to(self.cursor, false);
                }
            }
            KeyCode::KeyV if shortcut && self.editable => self.insert(&clipboard()),
            _ => used = false,
        }
        (used, self.text != before)
    }
}

/// Start of the word before (`dir` < 0) or after `from`, spaces skipped like the game (simple fields
/// and panel lines, where the text has no line break).
pub(crate) fn word_pos(text: &[char], from: usize, dir: i32) -> usize {
    let mut i = from.min(text.len());
    if dir < 0 {
        while i > 0 && text[i - 1] == ' ' {
            i -= 1;
        }
        while i > 0 && text[i - 1] != ' ' {
            i -= 1;
        }
    } else {
        let n = text.len();
        while i < n && text[i] != ' ' {
            i += 1;
        }
        while i < n && text[i] == ' ' {
            i += 1;
        }
    }
    i
}

/// Horizontal scrolling of a field of `n` characters, `inner` pixels wide, when its caret or its
/// anchor is placed on `pos`, like the game: a place on the first visible character `start` brings
/// back a whole page (as many characters as there are, at the END of the text, that fit), one past
/// the last visible character moves the view by as many characters as are missing (characters, not
/// pixels: with a wide one the caret can stay out of view), one before the view starts it there.
/// `width(i)`: advance of character `i`.
pub(crate) fn scroll_to(n: usize, width: impl Fn(usize) -> f32, start: &mut usize, pos: usize, inner: i32) {
    let fitting = |chars: &mut dyn Iterator<Item = usize>| {
        let mut acc = 0.0f32;
        chars
            .take_while(|&i| {
                acc += width(i);
                acc <= inner as f32
            })
            .count()
    };
    *start = (*start).min(n);
    let last = *start + fitting(&mut (*start..n));
    if pos == *start {
        *start = start.saturating_sub(fitting(&mut (0..n).rev()));
    }
    if pos > last {
        *start += pos - last;
    } else if pos <= *start {
        *start = pos;
    }
    *start = (*start).min(n);
}

/// Advance of a styled character (bold included), like the measurement of text widths.
fn advance(m: &dyn rc_text::Metrics, c: &StyledChar) -> f32 {
    let (a, bold) = m.advance(&c.style.font, c.c);
    if c.style.bold { a + bold } else { a }
}

/// Physical key (position code): the one the game's shortcuts compare
/// (reassignable keys), unlike the shortcuts of the text fields.
pub fn physical_key(event: &winit::event::KeyEvent) -> Option<KeyCode> {
    match event.physical_key {
        winit::keyboard::PhysicalKey::Code(c) => Some(c),
        _ => None,
    }
}

/// Key passed to the input fields ONLY: with Ctrl, the letter of the keyboard layout (the game
/// reads key codes according to the layout: Ctrl+A on AZERTY is the key
/// marked A), otherwise the physical key. The game's shortcuts use [`physical_key`].
pub fn edit_key(event: &winit::event::KeyEvent, mods: ModifiersState) -> Option<KeyCode> {
    use winit::keyboard::{Key, PhysicalKey};
    const LETTERS: [KeyCode; 26] = [
        KeyCode::KeyA,
        KeyCode::KeyB,
        KeyCode::KeyC,
        KeyCode::KeyD,
        KeyCode::KeyE,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyI,
        KeyCode::KeyJ,
        KeyCode::KeyK,
        KeyCode::KeyL,
        KeyCode::KeyM,
        KeyCode::KeyN,
        KeyCode::KeyO,
        KeyCode::KeyP,
        KeyCode::KeyQ,
        KeyCode::KeyR,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyU,
        KeyCode::KeyV,
        KeyCode::KeyW,
        KeyCode::KeyX,
        KeyCode::KeyY,
        KeyCode::KeyZ,
    ];
    let PhysicalKey::Code(physical) = event.physical_key else { return None };
    if mods.control_key()
        && let Key::Character(s) = &event.logical_key
        && let Some(c) = s.chars().next().map(|c| c.to_ascii_lowercase())
        && c.is_ascii_lowercase()
    {
        return Some(LETTERS[(c as u8 - b'a') as usize]);
    }
    Some(physical)
}

/// Text of a keystroke for the input fields, to be taken here and nowhere else. With Ctrl,
/// winit returns on Windows the letter computed WITHOUT Ctrl (Ctrl+A gives "a"), whereas the game
/// only receives a control character, which it discards: so we read the text computed with all
/// the modifiers (Ctrl+A gives U+0001, discarded; AltGr, which arrives as Ctrl + Alt, gives its
/// real character, accepted).
pub fn typed_text(event: &winit::event::KeyEvent, mods: ModifiersState) -> Option<&str> {
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    let all = winit::platform::modifier_supplement::KeyEventExtModifierSupplement::text_with_all_modifiers(event);
    // Other platforms: no "all modifiers" text, Ctrl alone types nothing.
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let all = event.text.as_deref().filter(|_| mods.alt_key());
    keep_typed(event.text.as_deref(), all, mods)
}

/// Rule of [`typed_text`]: with Ctrl, the "all modifiers" text, kept as [`text_event`] says.
pub fn keep_typed<'a>(text: Option<&'a str>, all_mods: Option<&'a str>, mods: ModifiersState) -> Option<&'a str> {
    let t = if mods.control_key() { all_mods } else { text };
    t.filter(|t| text_event(t))
}

/// Characters of a keystroke that reach a field: the game types character by character and only
/// the chat ones (`§`, controls below space, DEL and line breaks refused), so a refused key leaves
/// the field, selection included, as it was. None when nothing is left.
pub(crate) fn chat_typed(s: &str) -> Option<String> {
    let t: String = s.chars().filter(|&c| rc_text::allowed_chat_char(c)).collect();
    (!t.is_empty()).then_some(t)
}

/// Text event (keystroke or IME commit) kept as typed input. Like the game's windowing layer, an
/// event is dropped whole when empty or when its first character is a C0 control or DEL; C1
/// controls (U+0080 to U+009F) go through, and each field then filters character by character
/// with [`rc_text::allowed_chat_char`].
pub fn text_event(t: &str) -> bool {
    t.chars().next().is_some_and(|c| c >= ' ' && c != '\u{7f}')
}

/// Internal fallback copy (system clipboard unreadable or empty).
#[cfg(not(test))]
static CLIPBOARD: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Text copied to the system clipboard.
pub fn copy_to_clipboard(s: String) {
    set_clipboard(s);
}

#[cfg(test)]
thread_local! {
    /// Tests: clipboard specific to each thread (neither the system's nor shared between tests).
    static TEST_CLIPBOARD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

pub(crate) fn set_clipboard(s: String) {
    #[cfg(test)]
    {
        TEST_CLIPBOARD.with_borrow_mut(|c| *c = s);
    }
    #[cfg(not(test))]
    {
        crate::links::set_clipboard(&s);
        *CLIPBOARD.lock().unwrap_or_else(|p| p.into_inner()) = s;
    }
}

/// System clipboard, otherwise the last internal copy.
pub(crate) fn clipboard() -> String {
    #[cfg(test)]
    {
        TEST_CLIPBOARD.with_borrow(Clone::clone)
    }
    #[cfg(not(test))]
    {
        let s = crate::links::get_clipboard();
        if !s.is_empty() {
            return s;
        }
        CLIPBOARD.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// Keys that move the focus: Tab and the arrows.
pub(crate) fn keyboard_input(k: KeyCode) -> bool {
    use KeyCode::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Tab};
    matches!(k, Tab | ArrowUp | ArrowDown | ArrowLeft | ArrowRight)
}

/// Keys that press what has the focus.
pub(crate) fn selection_key(k: KeyCode) -> bool {
    matches!(k, KeyCode::Enter | KeyCode::Space | KeyCode::NumpadEnter)
}

/// Scroll bar 6 wide of an area: left edge of the bar, top and height of the area, height of its
/// content.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bar {
    pub x: i32,
    pub y: i32,
    pub h: i32,
    pub content: i32,
}

impl Bar {
    fn max_scroll(&self) -> i32 {
        (self.content - self.h).max(0)
    }

    /// Handle height: proportional, at least 32, at most the height − 8 (that bound wins).
    pub fn handle(&self) -> i32 {
        (((self.h * self.h) as f32 / self.content as f32) as i32).max(32).min(self.h - 8)
    }

    /// Mouse on the bar (both horizontal bounds included), when there is something to scroll.
    pub fn over(&self, m: (f32, f32)) -> bool {
        let (x, y) = (self.x as f32, self.y as f32);
        self.max_scroll() > 0 && m.0 >= x && m.0 <= x + 6.0 && m.1 >= y && m.1 < y + self.h as f32
    }

    /// Shape of the mouse over the bar, `held` or not: its whole pixels count, as in the game.
    pub fn cursor(&self, mouse: Option<(f32, f32)>, held: bool) {
        bar_cursor(mouse.is_some_and(|m| self.over((m.0.floor(), m.1))), true, held);
    }

    /// Scroll once the mouse holding the bar went from `last` to `my`: above the area the top, below
    /// it the end, otherwise the motion scaled by the ratio of the content to the free height.
    pub fn dragged(&self, scroll: f64, last: f32, my: f32) -> f64 {
        let max = f64::from(self.max_scroll());
        if my < self.y as f32 {
            0.0
        } else if my > (self.y + self.h) as f32 {
            max
        } else {
            let k = (max.max(1.0) / f64::from(self.h - self.handle())).max(1.0);
            (scroll + f64::from(my - last) * k).clamp(0.0, max)
        }
    }
}

/// Read-only text in a frame (warnings): lines of 9 with a padding of 4, scrolled by the wheel
/// (9 a notch), the vertical arrows with focus and its bar, drawn outside the frame on the right.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextArea {
    pub lines: Vec<Vec<StyledChar>>,
    pub scroll: f64,
    /// Mouse ordinate while the bar is held.
    grab: Option<f32>,
}

impl TextArea {
    const RATE: f64 = 9.0;

    pub fn new(lines: Vec<Vec<StyledChar>>) -> TextArea {
        TextArea { lines, ..Default::default() }
    }

    /// Height of the content, padding included.
    pub fn content(&self) -> i32 {
        9 * self.lines.len() as i32 + 8
    }

    fn max_scroll(&self, h: i32) -> f64 {
        f64::from((self.content() - h).max(0))
    }

    pub fn set_scroll(&mut self, s: f64, h: i32) {
        self.scroll = s.clamp(0.0, self.max_scroll(h));
    }

    /// Its scroll bar, on the right of the frame.
    fn bar(&self, (x, y, w, h): (i32, i32, i32, i32)) -> Bar {
        Bar { x: x + w, y, h, content: self.content() }
    }

    fn bar_height(&self, h: i32) -> i32 {
        self.bar((0, 0, 0, h)).handle()
    }

    /// Handle top (whole steps of the scroll).
    fn bar_y(&self, y: i32, h: i32) -> i32 {
        let max = self.max_scroll(h) as i32;
        if max == 0 { y } else { (self.scroll as i32 * (h - self.bar_height(h)) / max + y).max(y) }
    }

    /// A motion without the bar held does nothing.
    fn drag(&mut self, r: (i32, i32, i32, i32), my: f32) {
        let Some(last) = self.grab else { return };
        self.grab = Some(my);
        self.scroll = self.bar(r).dragged(self.scroll, last, my);
    }
}

/// Kind of a component.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    TextArea(Box<TextArea>),
    Button,
    /// Cycle button "name: value" (§ 1.4): returns [`Event::Cycle`].
    Cycle,
    /// Icon button (square sprite of that size centred; tooltip only if given).
    Icon(&'static str, i32),
    /// Text and icon button: scrolling message on the left, sprite (width, height) at 2 px from the
    /// right edge.
    IconText(&'static str, i32, i32),
    /// Button drawn by a sprite at its size (`<name>`, `<name>_highlighted` on hover or
    /// focus, `<name>_disabled` inactive): difficulty lock, social interaction buttons.
    Sprite(&'static str),
    /// Slider (§ 1.5): position in [0, 1], number of notches (0 = continuous), adjust mode.
    Slider {
        value: f64,
        steps: u32,
        adjusting: bool,
    },
    /// Checkbox: state and label lines (`Widget::checkbox`).
    Checkbox {
        checked: bool,
        lines: Vec<Vec<StyledChar>>,
    },
    Field(Box<TextField>),
    /// Something the screen draws itself (text, item, multi-line input of a server dialog) that takes
    /// the focus and the clicks: [`Event::Press`] on a click, with a sound if `sound`, and on Enter or
    /// Space, always silent. `outline`: white frame of 1 px with the focus; `extra`: pixels on the
    /// right that answer the mouse too (scroll bar). The screen chooses the shape of the cursor.
    Area {
        sound: bool,
        outline: bool,
        extra: i32,
    },
    /// Section title (bold underlined, focusable).
    Title,
    /// Simple text, not focusable: colour, centred.
    Label {
        color: u32,
        centered: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub msg: Vec<StyledChar>,
    /// Tooltip lines (already cut at 170), and its text in one piece for the narrator.
    pub tooltip: Vec<Vec<StyledChar>>,
    pub(crate) tip: String,
    /// What the narrator reads besides the rule of its kind.
    pub(crate) say: Option<Box<Say>>,
    pub active: bool,
    pub visible: bool,
    /// Drawn by the panel. False keeps a visible widget focusable and clickable without drawing
    /// it (the game's command block output field while it is empty).
    pub drawn: bool,
    pub alpha: f32,
    pub kind: Kind,
    /// In the scrolling list: `y` in content coordinates.
    pub in_list: bool,
}

impl Widget {
    pub fn new(id: u32, kind: Kind, x: i32, y: i32, w: i32, h: i32, msg: Vec<StyledChar>) -> Widget {
        Widget {
            id,
            x,
            y,
            w,
            h,
            msg,
            tooltip: Vec::new(),
            tip: String::new(),
            say: None,
            active: true,
            visible: true,
            drawn: true,
            alpha: 1.0,
            kind,
            in_list: false,
        }
    }

    pub fn button(id: u32, x: i32, y: i32, w: i32, msg: &str) -> Widget {
        Widget::new(id, Kind::Button, x, y, w, 20, chars(msg))
    }

    /// Checkbox: 17 px box, label 4 px to its right; as wide as box and label unless `max_width`
    /// is smaller. The label is cut at the checkbox's whole width (box included, like the game)
    /// into two lines at most, the second ending with "..." in `dots` style (the message's own
    /// style) when more remain; height of the box or of the lines, whichever is taller.
    pub fn checkbox(
        m: &dyn rc_text::Metrics,
        id: u32,
        (x, y): (i32, i32),
        checked: bool,
        msg: Vec<StyledChar>,
        max_width: Option<i32>,
        dots: &rc_text::CharStyle,
    ) -> Widget {
        let natural = 17 + 4 + rc_text::width(m, &msg);
        let w = max_width.map_or(natural, |mw| natural.min(mw));
        let lines = checkbox_lines(m, &msg, w, dots);
        let h = (9 * lines.len() as i32).max(17);
        Widget::new(id, Kind::Checkbox { checked, lines }, x, y, w, h, msg)
    }

    pub fn inactive(mut self) -> Widget {
        self.active = false;
        self
    }

    /// Tooltip cut at 170 wide (§ 1.8).
    pub fn with_tooltip(mut self, gui: &Gui, text: &str) -> Widget {
        self.set_tooltip(gui, text);
        self
    }

    pub fn set_tooltip(&mut self, gui: &dyn rc_text::Metrics, text: &str) {
        self.set_tooltip_chars(gui, &chars(text));
    }

    /// [`Self::set_tooltip`] with a styled text.
    pub(crate) fn set_tooltip_chars(&mut self, gui: &dyn rc_text::Metrics, text: &[StyledChar]) {
        self.tooltip = if text.is_empty() { Vec::new() } else { rc_text::wrap(gui, text, 170.0) };
        self.tip = text.iter().map(|c| c.c).collect();
    }

    /// Lines of the tooltip displayed on hover or focus: the one given by the screen only.
    fn shown_tooltip(&self) -> &[Vec<StyledChar>] {
        &self.tooltip
    }

    fn focusable(&self) -> bool {
        self.usable() && !matches!(self.kind, Kind::Label { .. })
    }

    /// Visible and active: what the keyboard needs, like the mouse, to press a button or edit a
    /// field (focus can stay on a widget that became inactive).
    fn usable(&self) -> bool {
        self.visible && self.active
    }
}

/// Entry of a selection list (languages): height and centred label.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub top: i32,
    pub h: i32,
    pub label: Vec<StyledChar>,
}

/// Scrolling list (§ 1.9).
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub row_width: i32,
    pub scroll: f64,
    /// Height of the content (sum of the entries + 4).
    pub content: i32,
    /// Wheel step (default height / 2).
    pub step: i32,
    /// Selectable entries (language list); empty for the component lists.
    pub entries: Vec<Entry>,
    pub selected: Option<usize>,
    pub inworld: bool,
    /// Entries drawn by the screen (`Panel::draw_with`): neither label nor selection here.
    pub custom_rows: bool,
    /// Its entries can be chosen: the one under the mouse has a grey outline.
    pub selectable: bool,
    /// The arrows outline an entry without choosing it (`Event::Highlight`).
    pub arrows_only_highlight: bool,
    /// The list has focus (entry clicked or chosen with the arrows, no component focused):
    /// outline of the chosen entry white instead of grey.
    pub focused: bool,
    /// List background and separators drawn (false for the statistics lists).
    pub background: bool,
    pub separators: bool,
    /// Pixels between the rows and the scroll bar.
    pub bar_gap: i32,
    /// How far a row reaches above and below its components. `None`: scrolling pane without rows
    /// (dialogs), whose components all keep their tooltip on focus, in view or not, like the game.
    pub row_margin: Option<(i32, i32)>,
    /// `Some(margin)`: a component that takes the focus scrolls the list only when the keyboard gave
    /// it and it sticks out, to `margin` px beyond its edge (dialogs). `None`: always, 2 px.
    pub keyboard_reveal: Option<i32>,
    /// Rows of components for the narrator, top and height in the content (empty: found from the
    /// components).
    pub(crate) rows: Vec<(i32, i32)>,
}

impl List {
    pub fn new(x: i32, y: i32, w: i32, h: i32, row_width: i32, item_h: i32) -> List {
        List {
            x,
            y,
            w,
            h,
            row_width,
            scroll: 0.0,
            content: 4,
            step: item_h / 2,
            entries: Vec::new(),
            selected: None,
            inworld: true,
            custom_rows: false,
            selectable: true,
            arrows_only_highlight: false,
            focused: false,
            background: true,
            separators: true,
            bar_gap: 8,
            row_margin: Some((0, 0)),
            keyboard_reveal: None,
            rows: Vec::new(),
        }
    }

    /// Rectangle of an entry on screen (scrolling applied): x, y, width, height.
    pub fn entry_rect(&self, i: usize) -> Option<(i32, i32, i32, i32)> {
        let e = self.entries.get(i)?;
        Some((self.row_left(), self.screen_y(2 + e.top), self.row_width, e.h))
    }

    /// The mouse is on the titles written in the first `h` pixels of the list, above its entries.
    pub(crate) fn over_titles(&self, m: (f32, f32), h: i32) -> bool {
        let inside = |v: f32, from: i32, size: i32| (from as f32..(from + size) as f32).contains(&v);
        let top = self.screen_y(2);
        inside(m.1, self.y, self.h) && inside(m.1, top, h) && inside(m.0, self.row_left(), self.row_width)
    }

    /// Entry under the mouse (full rectangle of the row).
    pub fn entry_under(&self, m: (f32, f32)) -> Option<usize> {
        self.entry_at(m)
    }

    pub fn row_left(&self) -> i32 {
        self.x + self.w / 2 - self.row_width / 2
    }

    pub fn max_scroll(&self) -> f64 {
        f64::from((self.content - self.h).max(0))
    }

    pub fn set_scroll(&mut self, s: f64) {
        self.scroll = s.clamp(0.0, self.max_scroll());
    }

    fn bar_x(&self) -> i32 {
        self.row_left() + self.row_width + self.bar_gap
    }

    fn bar_height(&self) -> i32 {
        ((self.h * self.h) / self.content.max(1)).clamp(32, (self.h - 8).max(32))
    }

    fn contains(&self, m: (f32, f32)) -> bool {
        m.0 >= self.x as f32 && m.0 < (self.x + self.w) as f32 && m.1 >= self.y as f32 && m.1 < (self.y + self.h) as f32
    }

    /// Screen ordinate of a content ordinate.
    pub(crate) fn screen_y(&self, y: i32) -> i32 {
        self.y - self.scroll.floor() as i32 + y
    }

    /// Chooses an entry with the keyboard and brings it into view.
    pub(crate) fn select(&mut self, i: usize) {
        let Some(e) = self.entries.get(i) else { return };
        let (top, bottom) = (2 + e.top, 2 + e.top + e.h);
        self.selected = Some(i);
        self.reveal(top, bottom);
    }

    /// Brings `[top, bottom]` (content) into the visible area, margin 2.
    fn reveal(&mut self, top: i32, bottom: i32) {
        let (vt, vb) = (self.scroll as i32, self.scroll as i32 + self.h);
        if top - 2 < vt {
            self.set_scroll(f64::from(top - 2));
        } else if bottom + 2 > vb {
            self.set_scroll(f64::from(bottom + 2 - self.h));
        }
    }

    /// The keyboard gave the focus to a component at `[top, bottom]` (content): scrolls it into
    /// view if it sticks out, to `margin` px beyond it.
    fn reveal_past(&mut self, top: i32, bottom: i32, margin: i32) {
        let (above, below) = (self.screen_y(top) - self.y, self.screen_y(bottom) - (self.y + self.h));
        if above < 0 {
            self.set_scroll(self.scroll + f64::from(above - margin));
        } else if below > 0 {
            self.set_scroll(self.scroll + f64::from(below + margin));
        }
    }

    /// Entry under the mouse (useful area: entry shrunk by 2).
    pub(crate) fn entry_at(&self, m: (f32, f32)) -> Option<usize> {
        if !self.contains(m) {
            return None;
        }
        let left = self.row_left() as f32;
        if m.0 < left || m.0 >= left + self.row_width as f32 {
            return None;
        }
        let cy = m.1 - self.y as f32 + self.scroll.floor() as f32;
        self.entries.iter().position(|e| cy >= (2 + e.top) as f32 && cy < (2 + e.top + e.h) as f32)
    }
}

/// Return of a component to the owning screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Button (mouse or validation).
    Press(u32),
    /// Cycle button: +1 next, −1 previous (Shift or wheel up).
    Cycle(u32, i32),
    /// New position of a slider (mouse or arrows).
    Slide(u32, f64),
    /// Slider released.
    SlideEnd(u32),
    /// Discrete slider in adjust mode: previous (−1) or next (+1) value.
    Step(u32, i32),
    Toggle(u32, bool),
    /// Text modified.
    Edit(u32),
    /// List entry chosen (click), and validated (double click or validation).
    Select(usize),
    Activate(usize),
    /// List entry reached with the arrows, in a list where they do not choose it.
    Highlight(usize),
}

/// Components of a screen, focus, list and tooltip.
#[derive(Default)]
pub struct Panel {
    pub widgets: Vec<Widget>,
    pub list: Option<List>,
    pub focus: Option<usize>,
    hover: Option<usize>,
    /// Row of the list under the mouse at the last draw.
    hover_row: Option<usize>,
    /// Slider held by the mouse.
    dragging: Option<usize>,
    bar_drag: bool,
    /// The last input is the keyboard ([`Panel::note_key`]) and no longer the mouse: the focus is
    /// highlighted and shows its tooltip, nothing is hovered, the mouse cursor is hidden.
    pub keyboard: bool,
    /// Place of the mouse at its last motion.
    mouse_at: Option<(f32, f32)>,
    /// Place of the mouse when the keyboard became the last input.
    mouse_rest: Option<(f32, f32)>,
    /// Clicks to sound.
    pub clicks: u32,
    last_select: Option<(Instant, usize)>,
    /// Screen size at the last draw (starting edge of the arrows without focus).
    pub screen: (i32, i32),
    pub(crate) last_click: ClickTimer,
    /// Text field held by the mouse (the selection follows the drag).
    drag_field: Option<usize>,
}

impl Panel {
    pub fn new(widgets: Vec<Widget>) -> Panel {
        Panel { widgets, ..Default::default() }
    }

    pub fn get(&self, id: u32) -> Option<&Widget> {
        self.widgets.iter().find(|w| w.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Widget> {
        self.widgets.iter_mut().find(|w| w.id == id)
    }

    /// A text field has the focus and takes what is typed.
    pub(crate) fn typing(&self) -> bool {
        let edited = |k: &Kind| matches!(k, Kind::Field(t) if t.editing);
        self.focus.and_then(|i| self.widgets.get(i)).is_some_and(|w| w.usable() && edited(&w.kind))
    }

    /// Focus imposed by the screen (input field on opening).
    pub fn focus_widget(&mut self, id: u32) {
        let i = self.widgets.iter().position(|w| w.id == id);
        self.set_focus(i, true);
    }

    /// Initial focus (§ 1.11): first component if the last input is the keyboard. The screen was opened
    /// with Enter or Space, not Tab: a slider is highlighted without being adjusted yet.
    pub fn initial_focus(&mut self, keyboard: bool) {
        self.keyboard = keyboard;
        if keyboard {
            self.tab(false);
            if let Some(Kind::Slider { adjusting, .. }) = self.focus.map(|i| &mut self.widgets[i].kind) {
                *adjusting = false;
            }
        }
    }

    /// The focus is taken off its component (screen left for another one).
    pub(crate) fn clear_focus(&mut self) {
        self.set_focus(None, false);
    }

    /// Screen rectangle of a component (list: scrolling applied).
    pub fn rect(&self, w: &Widget) -> (i32, i32, i32, i32) {
        match (&self.list, w.in_list) {
            (Some(l), true) => (w.x, l.screen_y(w.y), w.w, w.h),
            _ => (w.x, w.y, w.w, w.h),
        }
    }

    fn hit(&self, i: usize, m: (f32, f32)) -> bool {
        let w = &self.widgets[i];
        if !w.visible {
            return false;
        }
        if w.in_list && !self.list.as_ref().is_some_and(|l| l.contains(m)) {
            return false;
        }
        let (x, y, ww, hh) = self.rect(w);
        // A text area also answers over its bar.
        let ww = match w.kind {
            Kind::TextArea(_) => ww + 6,
            Kind::Area { extra, .. } => ww + extra,
            _ => ww,
        };
        let (x, y, ww, hh) = (x as f32, y as f32, ww as f32, hh as f32);
        m.0 >= x && m.0 < x + ww && m.1 >= y && m.1 < y + hh
    }

    pub(crate) fn at(&self, m: (f32, f32)) -> Option<usize> {
        (0..self.widgets.len()).rev().find(|&i| self.hit(i, m))
    }

    fn set_focus(&mut self, f: Option<usize>, by_mouse_or_tab: bool) {
        if self.focus == f {
            return;
        }
        if let Some(old) = self.focus.and_then(|i| self.widgets.get_mut(i)) {
            if let Kind::Slider { adjusting, .. } = &mut old.kind {
                *adjusting = false;
            }
            if let Kind::Field(t) = &mut old.kind {
                (t.focus_at, t.editing) = (None, true);
            }
        }
        self.focus = f;
        let Some(i) = f else { return };
        if let Some(l) = &mut self.list {
            l.focused = false;
        }
        match &mut self.widgets[i].kind {
            Kind::Slider { adjusting, .. } => *adjusting = by_mouse_or_tab,
            Kind::Field(t) => (t.focus_at, t.editing) = (Some(Instant::now()), by_mouse_or_tab),
            _ => {}
        }
        if self.widgets[i].in_list {
            let (top, bottom) = (self.widgets[i].y, self.widgets[i].y + self.widgets[i].h);
            if let Some(l) = &mut self.list {
                match l.keyboard_reveal {
                    None => l.reveal(top, bottom),
                    Some(margin) if self.keyboard => l.reveal_past(top, bottom, margin),
                    Some(_) => {}
                }
            }
        }
    }

    /// Tab / Shift+Tab (§ 1.11): at the end of the order, the focus restarts from the other end in the same
    /// keystroke, like the game (focus removed then new search).
    fn tab(&mut self, back: bool) {
        let order: Vec<usize> = (0..self.widgets.len()).filter(|&i| self.widgets[i].focusable()).collect();
        if order.is_empty() {
            return;
        }
        let pos = self.focus.and_then(|f| order.iter().position(|&i| i == f));
        let next = match (pos, back) {
            (Some(p), false) => order.get(p + 1).copied(),
            (Some(p), true) => p.checked_sub(1).map(|p| order[p]),
            (None, _) => None,
        };
        let wrap = if back { order.last().copied() } else { Some(order[0]) };
        self.set_focus(next.or(wrap), true);
    }

    /// Spatial navigation with the arrows (§ 1.11) like the game; `d` = unit (dx, dy). The starting point
    /// is the one-pixel band right after the edge of the focused component (without focus:
    /// just before the opposite edge of the screen). Candidates first among those that overlap
    /// this band on the other axis, the nearest then the topmost / leftmost; otherwise the
    /// nearest by the distance between the middle of the starting edge and the middle of the
    /// candidate's entry edge.
    fn arrow(&mut self, d: (i32, i32)) {
        let horizontal = d.0 != 0;
        let positive = d.0 + d.1 > 0;
        // Rectangle with inclusive bounds (left, top, right, bottom).
        let bounds = |(x, y, w, h): (i32, i32, i32, i32)| (x, y, x + w - 1, y + h - 1);
        // Bound of a rectangle in a direction (true: direction of the movement) on the movement axis.
        let bound = |b: (i32, i32, i32, i32), forward: bool| {
            let (lo, hi) = if horizontal { (b.0, b.2) } else { (b.1, b.3) };
            if forward == positive { hi } else { lo }
        };
        let other = |b: (i32, i32, i32, i32)| if horizontal { (b.1, b.3) } else { (b.0, b.2) };
        let after = |a: i32, b: i32| if positive { a > b } else { b > a };
        let step = if positive { 1 } else { -1 };
        // Starting band: coordinate on the axis, extent on the other axis.
        let (start, span) = match self.focus {
            Some(f) => {
                let b = bounds(self.rect(&self.widgets[f]));
                (bound(b, true) + step, other(b))
            }
            None => {
                let (w, h) = self.screen;
                let b = (0, 0, w - 1, h - 1);
                (bound(b, false) - step, other(b))
            }
        };
        let mut primary: Option<((i32, i32), usize)> = None;
        let mut fallback: Option<(i64, usize)> = None;
        let centre = (span.0 + span.1) / 2;
        for (i, w) in self.widgets.iter().enumerate() {
            if Some(i) == self.focus || !w.focusable() {
                continue;
            }
            let b = bounds(self.rect(w));
            let (lo, hi) = other(b);
            let entry = bound(b, false);
            if lo.max(span.0) <= hi.min(span.1) {
                let ahead = after(entry, start) || (entry == start && after(bound(b, true), start));
                // Nearest on the axis, then the smallest lower edge of the other axis.
                let key = (if positive { entry } else { -entry }, lo);
                if ahead && primary.is_none_or(|p| key < p.0) {
                    primary = Some((key, i));
                }
            }
            if after(entry, start) {
                let c = (lo + hi) / 2;
                let (da, db) = (i64::from(entry - start), i64::from(c - centre));
                let dist = da * da + db * db;
                if fallback.is_none_or(|v| dist < v.0) {
                    fallback = Some((dist, i));
                }
            }
        }
        if let Some(i) = primary.map(|p| p.1).or_else(|| fallback.map(|v| v.1)) {
            self.set_focus(Some(i), false);
        }
    }

    /// Mouse moved (GUI units). After the keyboard, it is the last input again once more than 7 px
    /// away from where it was left.
    pub fn motion(&mut self, m: (f32, f32), out: &mut Vec<Event>) {
        self.mouse_at = Some(m);
        if self.keyboard {
            let rest = *self.mouse_rest.get_or_insert(m);
            self.keyboard = !crate::input_mode::away(rest, m);
        }
        if let Some(i) = self.dragging {
            self.slide_to(i, m.0, out);
        }
        if let Some(i) = self.drag_field
            && self.focus == Some(i)
        {
            let (wx, ww) = (self.rect(&self.widgets[i]).0, self.widgets[i].w);
            if let Kind::Field(t) = &mut self.widgets[i].kind {
                t.drag(m.0.floor() as i32 - wx, ww);
            }
        }
        for i in 0..self.widgets.len() {
            let r = self.rect(&self.widgets[i]);
            if let Kind::TextArea(a) = &mut self.widgets[i].kind {
                a.drag(r, m.1);
            }
        }
        if self.bar_drag
            && let Some(l) = &mut self.list
        {
            let max = l.max_scroll();
            if m.1 < l.y as f32 {
                l.set_scroll(0.0);
            } else if m.1 > (l.y + l.h) as f32 {
                l.set_scroll(max);
            } else {
                let ha = l.bar_height();
                let ya = (l.scroll * f64::from(l.h - ha) / max.max(1.0)) as f32 + l.y as f32;
                let dy = m.1 - (ya + ha as f32 / 2.0);
                let k = (max.max(1.0) / f64::from((l.h - ha).max(1))).max(1.0);
                l.set_scroll(l.scroll + f64::from(dy) * k);
            }
        }
    }

    fn slide_to(&mut self, i: usize, mx: f32, out: &mut Vec<Event>) {
        let (x, w) = (f64::from(self.widgets[i].x), f64::from(self.widgets[i].w));
        let v = ((f64::from(mx) - (x + 4.0)) / (w - 8.0)).clamp(0.0, 1.0);
        let id = self.widgets[i].id;
        if let Kind::Slider { value, .. } = &mut self.widgets[i].kind
            && *value != v
        {
            *value = v;
            out.push(Event::Slide(id, v));
        }
    }

    /// Press of a mouse button (0 left); only the left acts.
    pub fn press(&mut self, m: (f32, f32), button: u8, shift: bool, out: &mut Vec<Event>) {
        self.press_at(m, button, shift, Instant::now(), out);
    }

    /// [`Self::press`] at the instant `now`, which decides a double click (the tests give it).
    pub(crate) fn press_at(&mut self, m: (f32, f32), button: u8, shift: bool, now: Instant, out: &mut Vec<Event>) {
        self.keyboard = false;
        if button != 0 {
            return;
        }
        // Scroll bar of the list.
        if let Some(l) = &self.list
            && l.max_scroll() > 0.0
            && l.contains(m)
            && m.0 >= l.bar_x() as f32
            && m.0 < (l.bar_x() + 6) as f32
        {
            self.bar_drag = true;
            return;
        }
        let Some(i) = self.at(m) else {
            self.set_focus(None, false);
            if let Some(l) = &mut self.list
                && let Some(e) = l.entry_at(m)
            {
                // Selection in a list: silent (the game plays no sound for an entry;
                // a screen that wants one, like the world list, adds it itself).
                l.selected = Some(e);
                l.focused = true;
                let double =
                    self.last_select.is_some_and(|(t, k)| k == e && now.saturating_duration_since(t).as_millis() < 250);
                self.last_select = Some((now, e));
                out.push(if double { Event::Activate(e) } else { Event::Select(e) });
            }
            return;
        };
        if !self.widgets[i].active {
            return;
        }
        self.set_focus(Some(i), true);
        let double = self.last_click.double(now, button);
        self.last_click.accept(now, button);
        let (id, wx, ww) = (self.widgets[i].id, self.rect(&self.widgets[i]).0, self.widgets[i].w);
        let (wy, wh) = (self.rect(&self.widgets[i]).1, self.widgets[i].h);
        match &mut self.widgets[i].kind {
            Kind::Button | Kind::Icon(..) | Kind::IconText(..) | Kind::Sprite(_) => {
                self.clicks += 1;
                out.push(Event::Press(id));
            }
            Kind::Cycle => {
                self.clicks += 1;
                out.push(Event::Cycle(id, if shift { -1 } else { 1 }));
            }
            Kind::Checkbox { checked, .. } => {
                *checked = !*checked;
                self.clicks += 1;
                out.push(Event::Toggle(id, *checked));
            }
            Kind::Slider { .. } => {
                self.dragging = Some(i);
                self.slide_to(i, m.0, out);
            }
            Kind::Field(t) => {
                t.editing = true;
                // Character under the mouse (real widths of the displayed glyphs), Shift extends the
                // selection, double click selects the word; then the selection follows the drag.
                t.click(m.0.floor() as i32 - wx, ww, shift, double);
                self.drag_field = Some(i);
            }
            // Focus without a sound; the bar is held only when there is something to scroll.
            Kind::TextArea(a) => {
                let r = (wx, wy, ww, wh);
                if a.bar(r).over(m) {
                    a.grab = Some(m.1);
                }
            }
            Kind::Area { sound, .. } => {
                self.clicks += u32::from(*sound);
                out.push(Event::Press(id));
            }
            Kind::Title | Kind::Label { .. } => {}
        }
    }

    /// Release: end of a slider drag (sound on release).
    pub fn release(&mut self, out: &mut Vec<Event>) {
        self.bar_drag = false;
        self.drag_field = None;
        for w in &mut self.widgets {
            if let Kind::TextArea(a) = &mut w.kind {
                a.grab = None;
            }
        }
        if let Some(i) = self.dragging.take() {
            self.clicks += 1;
            out.push(Event::SlideEnd(self.widgets[i].id));
        }
    }

    /// Wheel (notches, positive = upwards).
    pub fn wheel(&mut self, m: (f32, f32), dy: f64, out: &mut Vec<Event>) {
        self.keyboard = false;
        // A list or a text that has nothing to scroll leaves the wheel to what is under the mouse.
        if let Some(l) = &mut self.list
            && l.contains(m)
            && l.max_scroll() > 0.0
        {
            l.set_scroll(l.scroll - dy * f64::from(l.step));
            return;
        }
        if let Some(i) = self.at(m) {
            let h = self.widgets[i].h;
            if let Kind::TextArea(a) = &mut self.widgets[i].kind {
                a.set_scroll(a.scroll - dy * TextArea::RATE, h);
                return;
            }
        }
        if let Some(i) = self.at(m)
            && self.widgets[i].active
            && self.widgets[i].kind == Kind::Cycle
            && dy != 0.0
        {
            out.push(Event::Cycle(self.widgets[i].id, if dy > 0.0 { -1 } else { 1 }));
        }
    }

    /// Tab makes the keyboard the last input; so do the arrows, Enter and Space, unless a text field
    /// takes them. After any other key (a letter, Shift), it is still what it was.
    pub(crate) fn note_key(&mut self, k: KeyCode) {
        if !self.keyboard && crate::input_mode::steers(k, self.typing()) {
            (self.keyboard, self.mouse_rest) = (true, self.mouse_at);
        }
    }

    /// Key pressed; returns false if it was not used (Escape, screen shortcuts).
    pub fn key(&mut self, k: KeyCode, mods: ModifiersState, out: &mut Vec<Event>) -> bool {
        self.note_key(k);
        // Text field with focus: editing first (not once it is inactive or hidden).
        if let Some(i) = self.focus
            && self.widgets[i].usable()
            && let Kind::Field(t) = &mut self.widgets[i].kind
        {
            t.ignore_space = false;
            if t.editing {
                let (used, changed) = t.key(k, mods);
                if changed {
                    out.push(Event::Edit(self.widgets[i].id));
                }
                if used {
                    return true;
                }
            } else if selection_key(k) {
                (t.editing, t.ignore_space) = (true, k == KeyCode::Space);
                return true;
            }
        }
        match k {
            KeyCode::Tab => self.tab(mods.shift_key()),
            _ if selection_key(k) => {
                if let Some(i) = self.focus {
                    // An inactive or hidden widget leaves the key unused; only a slider still
                    // toggles its adjust mode, like the game's.
                    if !self.widgets[i].usable() && !matches!(self.widgets[i].kind, Kind::Slider { .. }) {
                        return false;
                    }
                    let id = self.widgets[i].id;
                    match &mut self.widgets[i].kind {
                        Kind::Button | Kind::Icon(..) | Kind::IconText(..) | Kind::Sprite(_) => {
                            self.clicks += 1;
                            out.push(Event::Press(id));
                        }
                        Kind::Cycle => {
                            self.clicks += 1;
                            out.push(Event::Cycle(id, if mods.shift_key() { -1 } else { 1 }));
                        }
                        Kind::Checkbox { checked, .. } => {
                            *checked = !*checked;
                            self.clicks += 1;
                            out.push(Event::Toggle(id, *checked));
                        }
                        Kind::Slider { adjusting, .. } => *adjusting = !*adjusting,
                        Kind::Area { .. } => out.push(Event::Press(id)),
                        _ => {}
                    }
                } else if let Some(e) = self.list.as_ref().and_then(|l| l.selected) {
                    out.push(Event::Activate(e));
                } else {
                    return false;
                }
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let dir = if k == KeyCode::ArrowLeft { -1 } else { 1 };
                let meta = self.focus.map(|i| (self.widgets[i].id, self.widgets[i].w));
                if let (Some(i), Some((id, w))) = (self.focus, meta)
                    && let Kind::Slider { value, steps, adjusting: true } = &mut self.widgets[i].kind
                {
                    // Discrete slider: previous / next value, computed by the screen.
                    if *steps > 0 {
                        out.push(Event::Step(id, dir));
                        return true;
                    }
                    let v = (*value + f64::from(dir) / f64::from(w - 8)).clamp(0.0, 1.0);
                    if v != *value {
                        *value = v;
                        out.push(Event::Slide(id, v));
                    }
                } else {
                    self.arrow((dir, 0));
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let dir = if k == KeyCode::ArrowUp { -1 } else { 1 };
                // Focused text area: scrolls by a line; at the end the arrow navigates.
                if let Some(i) = self.focus {
                    let h = self.widgets[i].h;
                    if let Kind::TextArea(a) = &mut self.widgets[i].kind {
                        let before = a.scroll;
                        a.set_scroll(before + f64::from(dir) * TextArea::RATE, h);
                        if a.scroll != before {
                            return true;
                        }
                    }
                }
                if self.focus.is_none()
                    && let Some(l) = &mut self.list
                    && !l.entries.is_empty()
                {
                    let n = l.entries.len();
                    let s = match l.selected {
                        Some(s) => (s as i32 + dir).clamp(0, n as i32 - 1) as usize,
                        None if dir < 0 => n - 1,
                        None => 0,
                    };
                    l.selected = Some(s);
                    l.focused = true;
                    let e = &l.entries[s];
                    let (top, bottom) = (2 + e.top, 2 + e.top + e.h);
                    l.reveal(top, bottom);
                    out.push(if l.arrows_only_highlight { Event::Highlight(s) } else { Event::Select(s) });
                } else {
                    self.arrow((0, dir));
                }
            }
            _ => return false,
        }
        true
    }

    /// Character typed (text field with focus).
    pub fn typed(&mut self, s: &str, out: &mut Vec<Event>) {
        if let Some(i) = self.focus
            && self.widgets[i].usable()
            && let Kind::Field(t) = &mut self.widgets[i].kind
            && t.editable
            && t.editing
            && !(std::mem::take(&mut t.ignore_space) && s == " ")
            && let Some(s) = chat_typed(s)
        {
            // Content compared, not the length: a selection replaced by as many characters is an edit.
            let before = t.text.clone();
            t.insert(&s);
            if t.text != before {
                out.push(Event::Edit(self.widgets[i].id));
            }
        }
    }

    /// Drawing: list, components, then tooltip (last layer). `time` in seconds.
    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, mouse: Option<(f32, f32)>, time: f64) {
        self.draw_with(gui, q, mouse, time, &mut |_, _, _| {});
    }

    /// Drawing, with the list entries drawn by `rows` (clipping of the active list).
    pub fn draw_with(
        &mut self,
        gui: &mut Gui,
        q: &wgpu::Queue,
        mouse: Option<(f32, f32)>,
        time: f64,
        rows: &mut dyn FnMut(&mut Gui, &wgpu::Queue, &List),
    ) {
        self.hover_at(mouse);
        self.screen = (gui.width as i32, gui.height as i32);
        self.request_cursor(mouse);
        if self.keyboard {
            request_cursor(Cursor::Hidden);
        }
        if let Some(l) = &self.list {
            draw_list_back(gui, q, l, self.hover_row.filter(|_| !self.keyboard));
            gui.set_clip(Some([l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h) as f32]));
            rows(gui, q, l);
            for i in 0..self.widgets.len() {
                let w = &self.widgets[i];
                if w.in_list && w.visible && w.drawn {
                    self.draw_widget(gui, q, i, time);
                }
            }
            gui.set_clip(None);
            draw_list_front(gui, l);
        }
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.in_list && w.visible && w.drawn {
                self.draw_widget(gui, q, i, time);
            }
        }
        if let Some((i, by_mouse)) = self.tooltip_target(mouse) {
            let w = &self.widgets[i];
            draw_tooltip(gui, q, w.shown_tooltip(), self.rect(w), mouse.filter(|_| by_mouse));
        }
    }

    /// What is under the mouse, found at each draw: no component after the keyboard.
    pub(crate) fn hover_at(&mut self, mouse: Option<(f32, f32)>) {
        self.hover = mouse.filter(|_| !self.keyboard).and_then(|m| self.at(m));
        self.hover_row = self
            .list
            .as_ref()
            .zip(mouse)
            .and_then(|(l, m)| l.entry_at(m).or_else(|| l.component_row_at(&self.widgets, m)));
    }

    /// Component whose tooltip is displayed, and whether the mouse places it: the focused one, on
    /// screen, if the last input is the keyboard, otherwise a hovered one. The rows of a list (labels
    /// under their control) answer the mouse whatever the last input. Only the components
    /// with a tooltip given by the screen count, like in the game: one without (an icon button, a
    /// list drawn by its screen, the button over a game rule row) does not hide the tooltip of
    /// another.
    pub(crate) fn tooltip_target(&self, mouse: Option<(f32, f32)>) -> Option<(usize, bool)> {
        let has_tooltip = |&i: &usize| !self.widgets[i].shown_tooltip().is_empty();
        let hovered = |&i: &usize| mouse.is_some_and(|m| self.hit(i, m));
        let mut with_tooltip = (0..self.widgets.len()).filter(has_tooltip);
        if !self.keyboard {
            return Some((with_tooltip.find(hovered)?, true));
        }
        if let Some(i) = self.focus.filter(|&i| self.on_screen(i)).filter(has_tooltip) {
            return Some((i, false));
        }
        let row = |&i: &usize| self.widgets[i].in_list && matches!(self.widgets[i].kind, Kind::Label { .. });
        Some((with_tooltip.filter(row).find(hovered)?, true))
    }

    /// The component is visible and, in a list, its row still touches the list area: the game does
    /// not draw the other rows, so nothing in them asks for a tooltip.
    fn on_screen(&self, i: usize) -> bool {
        let w = &self.widgets[i];
        let (_, y, _, h) = self.rect(w);
        w.visible
            && match self.list.as_ref().filter(|_| w.in_list).and_then(|l| Some((l, l.row_margin?))) {
                Some((l, (above, below))) => y + h + below >= l.y && y - above <= l.y + l.h,
                None => true,
            }
    }

    /// Cursor shape wanted by the hovered component (scroll bar included).
    fn request_cursor(&self, mouse: Option<(f32, f32)>) {
        let Some(m) = mouse else { return };
        if let Some(l) = &self.list
            && l.max_scroll() > 0.0
            && l.contains(m)
            && m.0 >= l.bar_x() as f32
            && m.0 < (l.bar_x() + 6) as f32
        {
            request_cursor(if self.bar_drag { Cursor::ResizeNs } else { Cursor::Hand });
            return;
        }
        if self.bar_drag {
            request_cursor(Cursor::ResizeNs);
            return;
        }
        let Some(i) = self.dragging.or(self.hover) else { return };
        let w = &self.widgets[i];
        let c = match &w.kind {
            Kind::Label { .. } | Kind::Title | Kind::Area { .. } => return,
            // Only its bar changes the cursor, when there is something to scroll.
            Kind::TextArea(a) => {
                return a.bar(self.rect(w)).cursor(Some(m), a.grab.is_some());
            }
            _ if !w.active => Cursor::NotAllowed,
            Kind::Slider { .. } if self.dragging == Some(i) => Cursor::ResizeEw,
            Kind::Field(t) if !t.editable => Cursor::NotAllowed,
            Kind::Field(_) => Cursor::IBeam,
            _ => Cursor::Hand,
        };
        request_cursor(c);
    }

    /// Component `i` is drawn as the one the next press acts on: the hovered one after the mouse, the
    /// one with the focus after the keyboard, never both.
    pub(crate) fn highlighted(&self, i: usize) -> bool {
        Some(i) == if self.keyboard { self.focus } else { self.hover }
    }

    /// [`Self::highlighted`] of the component `id`.
    pub(crate) fn highlighted_id(&self, id: u32) -> bool {
        self.widgets.iter().position(|w| w.id == id).is_some_and(|i| self.highlighted(i))
    }

    fn draw_widget(&self, gui: &mut Gui, q: &wgpu::Queue, i: usize, time: f64) {
        let w = &self.widgets[i];
        let (x, y, ww, hh) = self.rect(w);
        let (xf, yf, wf, hf) = (x as f32, y as f32, ww as f32, hh as f32);
        let hovered = self.hover == Some(i);
        let focused = self.focus == Some(i);
        let highlighted = self.highlighted(i);
        let a = ((w.alpha.clamp(0.0, 1.0) * 255.0) as u32) << 24;
        let tint = a | 0x00ff_ffff;
        let text_color = if w.active { tint } else { a | 0x00a0_a0a0 };
        match &w.kind {
            Kind::Button | Kind::Cycle | Kind::Icon(..) | Kind::IconText(..) => {
                let sprite = if !w.active {
                    crate::gui::Pre::BUTTON_DISABLED
                } else if highlighted {
                    crate::gui::Pre::BUTTON_HIGHLIGHTED
                } else {
                    crate::gui::Pre::BUTTON
                };
                gui.sprite_pre(sprite, xf, yf, wf, hf, tint);
                match w.kind {
                    Kind::Icon(icon, size) => {
                        let (ix, iy) = centered_icon((x, y, ww, hh), (size, size));
                        gui.sprite(icon, ix as f32, iy as f32, size as f32, size as f32, tint);
                    }
                    Kind::IconText(icon, sw, sh) => {
                        let (mid, zone, (ix, iy)) = icon_text_layout((x, y, ww, hh), (sw, sh));
                        scrolling_text_at(gui, q, &w.msg, mid, zone, text_color, time);
                        gui.sprite(icon, ix as f32, iy as f32, sw as f32, sh as f32, tint);
                    }
                    _ => scrolling_text(gui, q, &w.msg, x + 2, y, x + ww - 2, y + hh, text_color, time),
                }
            }
            Kind::Sprite(name) => {
                let state = if !w.active {
                    "_disabled"
                } else if highlighted {
                    "_highlighted"
                } else {
                    ""
                };
                SPRITE_STATE_NAME.with_borrow_mut(|s| {
                    s.clear();
                    s.push_str(name);
                    s.push_str(state);
                    gui.sprite(s, xf, yf, wf, hf, tint);
                });
            }
            Kind::Slider { value, adjusting, .. } => {
                let reached = w.active && focused && self.keyboard;
                let bg = if reached && !adjusting { "widget/slider_highlighted" } else { "widget/slider" };
                gui.sprite(bg, xf, yf, wf, 20.0, tint);
                let handle = if w.active && (hovered || *adjusting && self.keyboard) {
                    "widget/slider_handle_highlighted"
                } else {
                    "widget/slider_handle"
                };
                let hx = x + (value * f64::from(ww - 8)).floor() as i32;
                gui.sprite(handle, hx as f32, yf, 8.0, hf, tint);
                scrolling_text(gui, q, &w.msg, x + 2, y, x + ww - 2, y + hh, text_color, time);
            }
            Kind::Checkbox { checked, lines } => {
                let s = match (checked, highlighted) {
                    (true, true) => "widget/checkbox_selected_highlighted",
                    (true, false) => "widget/checkbox_selected",
                    (false, true) => "widget/checkbox_highlighted",
                    (false, false) => "widget/checkbox",
                };
                gui.sprite(s, xf, yf, 17.0, 17.0, tint);
                let top = checkbox_text_top(y, lines.len());
                for (k, l) in lines.iter().enumerate() {
                    gui.text(q, l, xf + 21.0, (top + 9 * k as i32) as f32, text_color, true, 0);
                }
            }
            Kind::Field(t) => draw_field(gui, q, t, [x, y, ww, hh], focused && t.editing, highlighted),
            Kind::TextArea(a) => {
                let frame = if highlighted { "widget/text_field_highlighted" } else { "widget/text_field" };
                gui.sprite(frame, xf, yf, wf, hf, tint);
                let old = gui.clip();
                let r = [xf + 1.0, yf + 1.0, xf + wf - 1.0, yf + hf - 1.0];
                gui.set_clip(Some(match old {
                    Some(c) => [c[0].max(r[0]), c[1].max(r[1]), c[2].min(r[2]), c[3].min(r[3])],
                    None => r,
                }));
                // Only the lines that cross the frame are drawn.
                let top = yf + 4.0 - a.scroll as f32;
                let first = (((a.scroll - 13.0) / 9.0).floor().max(0.0)) as usize;
                let last = (((a.scroll + f64::from(hh)) / 9.0).ceil() as usize + 1).min(a.lines.len());
                for (k, l) in a.lines.iter().enumerate().take(last).skip(first) {
                    let ly = top + 9.0 * k as f32;
                    if ly + 9.0 >= yf && ly <= yf + hf {
                        gui.text(q, l, xf + 4.0, ly, tint, true, 0);
                    }
                }
                gui.set_clip(old);
                if a.max_scroll(hh) > 0.0 {
                    let bx = (x + ww) as f32;
                    gui.sprite("widget/scroller_background", bx, yf, 6.0, hf, 0xffff_ffff);
                    let bh = a.bar_height(hh);
                    gui.sprite("widget/scroller", bx, a.bar_y(y, hh) as f32, 6.0, bh as f32, 0xffff_ffff);
                }
            }
            Kind::Title => TITLE_CHARS.with_borrow_mut(|msg| {
                underlined_bold(&w.msg, msg);
                let tw = rc_text::width(gui, msg);
                let cx = x + ww / 2 - tw / 2;
                // Box of `width + 8` × 17 (margin 4), black background and white outline on focus.
                if focused {
                    let bx = cx - 4;
                    gui.fill(bx as f32, yf, (bx + tw + 8) as f32, (y + 17) as f32, 0xffff_ffff);
                    gui.fill((bx + 1) as f32, yf + 1.0, (bx + tw + 7) as f32, (y + 16) as f32, 0xff00_0000);
                }
                gui.text(q, msg, cx as f32, (y + 4) as f32, tint, true, 0);
            }),
            Kind::Area { outline, .. } => {
                if *outline && focused {
                    let (right, bottom) = (xf + wf, yf + hf);
                    gui.fill(xf, yf, right, yf + 1.0, tint);
                    gui.fill(xf, bottom - 1.0, right, bottom, tint);
                    gui.fill(xf, yf + 1.0, xf + 1.0, bottom - 1.0, tint);
                    gui.fill(right - 1.0, yf + 1.0, right, bottom - 1.0, tint);
                }
            }
            Kind::Label { color, centered } => {
                let tx = if *centered { x + ww / 2 - gui.visual_width(&w.msg) / 2 } else { x };
                gui.text(q, &w.msg, tx as f32, yf, *color, true, 0);
            }
        }
    }
}

fn draw_field(gui: &mut Gui, q: &wgpu::Queue, t: &TextField, rect: [i32; 4], editing: bool, highlighted: bool) {
    let blink = t.focus_at.is_some_and(|f| (f.elapsed().as_millis() / 300) % 2 == 0);
    draw_field_framed(gui, q, t, rect, editing, blink, editing || highlighted);
}

/// Cumulated widths (unrounded) of the characters of `chars` up to the first one whose rounded-up
/// cumulation exceeds `inner` (included), written into `sums` (emptied first, its room kept from
/// one frame to the next).
fn visible_widths(m: &dyn rc_text::Metrics, chars: &[StyledChar], inner: i32, sums: &mut Vec<f32>) {
    sums.clear();
    let mut acc = 0.0f32;
    for c in chars {
        acc += advance(m, c);
        sums.push(acc);
        if acc.ceil() as i32 > inner {
            break;
        }
    }
}

/// How many of the first characters of `chars` fit in `inner`: read from the cumulated widths
/// `sums` of [`visible_widths`] (one pass), or, with `RUSTCRAFT_OPT_FIELD_SINGLE_PASS_WIDTHS=0`,
/// by the old search that measures the text again for every character added (quadratic, same
/// result).
fn visible_count(m: &dyn rc_text::Metrics, chars: &[StyledChar], inner: i32, sums: &[f32], single_pass: bool) -> usize {
    if single_pass {
        return sums.iter().take_while(|s| s.ceil() as i32 <= inner).count();
    }
    let mut end = 0;
    while end < chars.len() && rc_text::width(m, &chars[..end + 1]) <= inner {
        end += 1;
    }
    end
}

/// Icon centred in a button: middle of the button minus half the icon (separate
/// integer divisions, like the game).
fn centered_icon((x, y, w, h): (i32, i32, i32, i32), (sw, sh): (i32, i32)) -> (i32, i32) {
    (x + w / 2 - sw / 2, y + h / 2 - sh / 2)
}

/// Text and icon button: centre of the text, text area (bounded before the icon) and position
/// of the icon, at 2 px from the right edge and vertically centred.
fn icon_text_layout((x, y, w, h): (i32, i32, i32, i32), (sw, sh): (i32, i32)) -> (i32, [i32; 4], (i32, i32)) {
    (x + w / 2, [x + 2, y, x + w - sw - 4, y + h], (x + w - sw - 2, y + h / 2 - sh / 2))
}

/// Useful width of the text of a field `w` wide (margin of 4 on each side if it has a frame).
fn inner_width(t: &TextField, w: i32) -> i32 {
    if t.bordered { w - 8 } else { w }
}

/// Base colour of a field's hint, like the game: a hint without any style takes the
/// dark grey (0x555555); a styled hint keeps its colours, the rest follows the text colour.
fn hint_color(hint: &[StyledChar], text_color: u32) -> u32 {
    if hint.iter().all(|c| c.style == rc_text::CharStyle::default()) { 0xff55_5555 } else { text_color }
}

/// Outline of the chosen entry of a list: white if the list has focus, grey otherwise.
pub fn selection_outline(list_focused: bool) -> u32 {
    if list_focused { 0xffff_ffff } else { 0xff80_8080 }
}

/// Input field like the game (cursor, selection, scrolling), with a blink supplied
/// by the caller; `[x, y, w, h]` is the field's frame.
pub(crate) fn draw_field_blink(
    gui: &mut Gui,
    q: &wgpu::Queue,
    t: &TextField,
    [x, y, w, h]: [i32; 4],
    focused: bool,
    blink: bool,
) {
    draw_field_framed(gui, q, t, [x, y, w, h], focused, blink, focused);
}

/// [`draw_field_blink`] with a frame `lit` on its own: a field under the mouse, or reached by the
/// arrows and not edited yet.
fn draw_field_framed(
    gui: &mut Gui,
    q: &wgpu::Queue,
    t: &TextField,
    [x, y, w, h]: [i32; 4],
    focused: bool,
    blink: bool,
    lit: bool,
) {
    if t.bordered {
        let s = if lit { "widget/text_field_highlighted" } else { "widget/text_field" };
        gui.sprite(s, x as f32, y as f32, w as f32, h as f32, 0xffff_ffff);
    }
    let (tx, ty) = if t.bordered { (x + 4, y + (h - 8) / 2) } else { (x, y) };
    let inner = if t.bordered { w - 8 } else { w };
    let color = if t.editable { t.text_color } else { t.uneditable_color };
    let mut drawn = t.drawn.borrow_mut();
    if t.text.is_empty() && !focused {
        t.offset.set(0);
        t.pending_scroll.borrow_mut().clear();
        (drawn.0, drawn.1) = (0, tx - x);
        drawn.2.clear();
        gui.text(q, &t.hint, tx as f32, ty as f32, hint_color(&t.hint, color), true, 0);
        return;
    }
    // Visible part from the scrolling, which only a place given to the cursor or to the anchor
    // changes. The styled characters are built again only when the text or its colours changed since
    // the last draw.
    let mut styled = t.styled.borrow_mut();
    if styled.0 != t.text || styled.1 != t.colors {
        let (text, colors, all) = &mut *styled;
        text.clone_from(&t.text);
        colors.clone_from(&t.colors);
        *all = chars(&t.value());
        if let Some(cs) = &t.colors {
            for (c, &rgb) in all.iter_mut().zip(cs) {
                c.style.color = Some(rgb);
            }
        }
    }
    let all = &styled.2;
    let width_of = |gui: &Gui, a: usize, b: usize| rc_text::width(gui, &all[a.min(all.len())..b.min(all.len())]);
    let offset = t.scrolled(gui, all, inner);
    // End of the visible part: cumulated widths from `offset` in the same order as the
    // measurement of a text (width = rounded-up cumulation), a single pass; the next cumulation
    // (first character that overflows) is kept for the click.
    let single_pass = rc_data::opt_switch!("RUSTCRAFT_OPT_FIELD_SINGLE_PASS_WIDTHS");
    let rest = &all[offset.min(all.len())..];
    visible_widths(gui, rest, inner, &mut drawn.2);
    let sums = &drawn.2;
    let end = offset + visible_count(gui, rest, inner, sums, single_pass);
    let prefix = |k: usize| match k.min(all.len()).saturating_sub(offset) {
        0 => 0,
        n if single_pass => sums.get(n - 1).map_or_else(|| width_of(gui, offset, k), |s| s.ceil() as i32),
        _ => width_of(gui, offset, k),
    };
    let (shown_w, cursor_w, anchor_w) = (prefix(end), prefix(t.cursor), prefix(t.anchor.clamp(offset, end)));
    let shown = &all[offset..end];
    // Centred: the visible part is centred in the whole width of the frame.
    let tx = if t.centered { x + (w - shown_w) / 2 } else { tx };
    (drawn.0, drawn.1) = (offset, tx - x);
    drop(drawn);
    let sh = t.shadow;
    if t.as_shown && gui.lang.bidirectional {
        let (before, after) = shown.split_at(t.cursor.clamp(offset, end) - offset);
        let mut x = tx;
        for part in [before, after] {
            let part = crate::sign_edit::shown_line(part.to_vec(), true);
            gui.text_forward(q, &part, x as f32, ty as f32, color, sh);
            x += rc_text::width(gui, &part);
        }
    } else {
        gui.text_forward(q, shown, tx as f32, ty as f32, color, sh);
    }
    // Cursor position like the game: one pixel after the text that precedes it (nothing if the
    // visible part is empty), one less in insertion (cursor before the end, or full field). Out of
    // the visible part it is not drawn; the selection and the IME then take the start of the text or
    // the whole width of the frame after it.
    let insert = t.cursor < all.len() || crate::book::u16_len(&t.text) >= t.max_len;
    let on_screen = (offset..=end).contains(&t.cursor);
    let cx = match on_screen {
        true if end > offset => tx + cursor_w + 1 - insert as i32,
        true => tx - insert as i32,
        false if t.cursor > end => tx + w,
        false => tx,
    };
    if focused && t.editable {
        crate::ime::field_cursor(cx, ty, 10);
    }
    if let Some(g) = &t.ghost
        && !insert
    {
        gui.text_string(q, &chars(g), (cx - 1) as f32, ty as f32, 0xff80_8080, sh);
    }
    // Selection: inversion then addition of blue (blue text on white), from the cursor to one
    // pixel before the anchor, bounded by the right edge of the field.
    if t.anchor.clamp(offset, end) != t.cursor {
        let hl_x = tx + anchor_w - 1;
        let (x0, x1) = (cx.min(x + w), hl_x.min(x + w));
        gui.text_highlight(x0.min(x1) as f32, (ty - 1) as f32, x0.max(x1) as f32, (ty + 10) as f32, t.invert_highlight);
    }
    if focused && blink && on_screen {
        if insert {
            gui.fill(cx as f32, (ty - 1) as f32, (cx + 1) as f32, (ty + 10) as f32, color);
        } else {
            gui.text(q, &chars("_"), cx as f32, ty as f32, color, sh, 0);
        }
    }
}

/// Scrolling centred text (§ 1.1) in `[left, right] × [top, bottom]`.
#[allow(clippy::too_many_arguments)]
pub fn scrolling_text(
    gui: &mut Gui,
    q: &wgpu::Queue,
    msg: &[StyledChar],
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    color: u32,
    time: f64,
) {
    scrolling_text_at(gui, q, msg, (left + right) / 2, [left, top, right, bottom], color, time);
}

/// Scrolling text in `[left, top, right, bottom]`, centred on `mid` when it fits (brought back
/// into the area).
pub fn scrolling_text_at(
    gui: &mut Gui,
    q: &wgpu::Queue,
    msg: &[StyledChar],
    mid: i32,
    [left, top, right, bottom]: [i32; 4],
    color: u32,
    time: f64,
) {
    let tw = rc_text::width(gui, msg);
    let ty = (top + bottom - 9) / 2 + 1;
    let zone = right - left;
    if tw <= zone {
        let cx = mid.clamp(left + tw / 2, right - tw / 2);
        gui.text(q, msg, (cx - tw / 2) as f32, ty as f32, color, true, 0);
        return;
    }
    let over = f64::from(tw - zone);
    let period = (over * 0.5).max(3.0);
    let s = (std::f64::consts::FRAC_PI_2 * (std::f64::consts::TAU * time / period).cos()).sin() / 2.0 + 0.5;
    let shift = (s * over).floor() as i32;
    let old = gui.clip();
    let r = [left as f32, top as f32, right as f32, bottom as f32];
    gui.set_clip(Some(match old {
        Some(c) => [c[0].max(r[0]), c[1].max(r[1]), c[2].min(r[2]), c[3].min(r[3])],
        None => r,
    }));
    gui.text(q, msg, (left - shift) as f32, ty as f32, color, true, 0);
    gui.set_clip(old);
}

/// Background and selectable entries of a list (§ 1.9, steps 1–2); `hovered`: entry under the mouse.
fn draw_list_back(gui: &mut Gui, q: &wgpu::Queue, l: &List, hovered: Option<usize>) {
    let bg = if l.inworld { "bg/inworld_menu_list_background" } else { "bg/menu_list_background" };
    let (x0, y0, x1, y1) = (l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h) as f32);
    if l.background {
        gui.sprite_tiled(bg, x0, y0, x1, y1, 32.0, 32.0, x1, y1 + l.scroll.floor() as f32);
    }
    gui.set_clip(Some([x0, y0, x1, y1]));
    if let Some(i) = hovered
        && l.selectable
        && l.selected != Some(i)
    {
        outline_row(gui, l, i, selection_outline(false));
    }
    for (i, e) in l.entries.iter().enumerate().filter(|_| !l.custom_rows) {
        let top = l.screen_y(2 + e.top);
        if top + e.h < l.y || top > l.y + l.h {
            continue;
        }
        if l.selected == Some(i) {
            outline_row(gui, l, i, selection_outline(l.focused));
        }
        let tw = rc_text::width(gui, &e.label);
        let cx = l.x + l.w / 2 - tw / 2;
        // Middle of the content: 2 px less than the row on each side.
        gui.text(q, &e.label, cx as f32, (top + 2 + (e.h - 4) / 2 - 9 / 2) as f32, 0xffff_ffff, true, 0);
    }
    gui.set_clip(None);
}

/// Black row with a 1 px outline around its whole rectangle: the entry chosen or hovered.
fn outline_row(gui: &mut Gui, l: &List, i: usize, color: u32) {
    let Some((x, y, w, h)) = l.entry_rect(i) else { return };
    let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
    gui.fill(x0, y0, x1, y1, color);
    gui.fill(x0 + 1.0, y0 + 1.0, x1 - 1.0, y1 - 1.0, 0xff00_0000);
}

/// Separators and scroll bar (§ 1.9, steps 3–4).
fn draw_list_front(gui: &mut Gui, l: &List) {
    let (head, foot) = if l.inworld {
        ("bg/inworld_header_separator", "bg/inworld_footer_separator")
    } else {
        ("bg/header_separator", "bg/footer_separator")
    };
    let (x0, x1) = (l.x as f32, (l.x + l.w) as f32);
    if l.separators {
        gui.sprite_tiled(head, x0, (l.y - 2) as f32, x1, l.y as f32, 32.0, 2.0, 0.0, 0.0);
        gui.sprite_tiled(foot, x0, (l.y + l.h) as f32, x1, (l.y + l.h + 2) as f32, 32.0, 2.0, 0.0, 0.0);
    }
    let max = l.max_scroll();
    if max > 0.0 {
        let bx = l.bar_x() as f32;
        gui.sprite("widget/scroller_background", bx, l.y as f32, 6.0, l.h as f32, 0xffff_ffff);
        let ha = l.bar_height();
        let ya = ((l.scroll.floor() * f64::from(l.h - ha) / max) as i32 + l.y).max(l.y);
        gui.sprite("widget/scroller", bx, ya as f32, 6.0, ha as f32, 0xffff_ffff);
    }
}

/// Corner of a tooltip of size `(w, h)` hung from the element the keyboard is on: under it, or above
/// where the screen `(sw, sh)` ends.
pub(crate) fn tooltip_under(
    (rx, ry, rw, rh): (i32, i32, i32, i32),
    (w, h): (i32, i32),
    (sw, sh): (i32, i32),
) -> (i32, i32) {
    let y = ry + rh + 4;
    let y = if y + h + 3 > sh { ry - h - 4 } else { y };
    let x = if rx + 3 + w > sw { (rx + rw - w - 3).max(4) } else { rx + 3 };
    (x, y)
}

/// Component tooltip (§ 1.8): box of `inventories.md` § 4.7, placed near the mouse
/// (or under the component with the keyboard).
pub fn draw_tooltip(
    gui: &mut Gui,
    q: &wgpu::Queue,
    lines: &[Vec<StyledChar>],
    r: (i32, i32, i32, i32),
    mouse: Option<(f32, f32)>,
) {
    let w = lines.iter().map(|l| rc_text::width(gui, l)).max().unwrap_or(0);
    let h = 10 * lines.len() as i32 - 2;
    let (sw, sh) = (gui.width as i32, gui.height as i32);
    let (_, ry, _, rh) = r;
    // Under the keyboard it hangs from the focused element.
    let (x, y) = match mouse.filter(|_| crate::input_mode::focus_rect().is_none()) {
        Some((mx, my)) => {
            let (sx, sy) = (mx.floor() as i32, my.floor() as i32);
            let mut x = sx + 12;
            if x + w > sw - 5 {
                x = (sx - 12 - w).max(9);
            }
            let mut y = sy + 3;
            let hr = rh.max(1) as f32;
            let ofs = |a: i32, b: i32| {
                let t = ((a - b).abs() as f32).min(hr) / hr;
                ((hr - 3.0) + (5.0 - (hr - 3.0)) * t).round() as i32
            };
            if ry + rh + 3 + ofs(0, 0) + h + 6 <= sh - 5 {
                y += ofs(y, ry);
            } else {
                y -= h + 6 + ofs(y, ry + rh);
            }
            (x, y)
        }
        None => tooltip_under(r, (w, h), (sw, sh)),
    };
    gui.tooltip_layer();
    let f = |v: i32| v as f32;
    gui.sprite_pre(crate::gui::Pre::TOOLTIP_BACKGROUND, f(x - 12), f(y - 12), f(w + 24), f(h + 24), 0xffff_ffff);
    gui.sprite_pre(crate::gui::Pre::TOOLTIP_FRAME, f(x - 12), f(y - 12), f(w + 24), f(h + 24), 0xffff_ffff);
    for (k, l) in lines.iter().enumerate() {
        gui.text(q, l, f(x), f(y + 10 * k as i32), 0xffff_ffff, true, 0);
    }
}

/// Background of the "in game" screens (§ 1.12): vertical gradient, no blur.
pub fn ingame_background(gui: &mut Gui) {
    gui.fill_gradient(0.0, 0.0, gui.width, gui.height, 0xC010_1010, 0xD010_1010);
}

/// Background of an "in game" screen (container, panel, book, technical block editor): the veil,
/// then the place of the subtitles, under the panel that follows (`Gui::draw_after_veil`).
pub fn ingame_ui_background(gui: &mut Gui) {
    ingame_background(gui);
    gui.veil_here();
}

/// Background of the menu screens (§ 1.12, steps 2–3): blur of what precedes (`menuBackgroundBlurriness`),
/// then repeated background texture (in a world or out of a world, over the panorama).
pub fn menu_background(gui: &mut Gui, blur: i32, inworld: bool) {
    gui.blur(blur);
    let (w, h) = (gui.width, gui.height);
    let bg = if inworld { "bg/inworld_menu_background" } else { "bg/menu_background" };
    gui.sprite_tiled(bg, 0.0, 0.0, w, h, 32.0, 32.0, 0.0, 0.0);
}

/// Background of a menu screen shown over the game (server dialog, waiting, link or command
/// confirmation): what [`menu_background`] needs, read once by the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MenuBackdrop {
    /// `menuBackgroundBlurriness`.
    pub blur: i32,
    /// A world is loaded: the in-world texture; otherwise the one drawn over the panorama.
    pub in_world: bool,
}

impl MenuBackdrop {
    pub fn draw(self, gui: &mut Gui) {
        menu_background(gui, self.blur, self.in_world);
    }
}

/// Centred text (screen titles): shadowed white.
pub fn centered(gui: &mut Gui, q: &wgpu::Queue, msg: &[StyledChar], cx: i32, y: i32, color: u32) {
    // Width of the drawn line (Arabic forms included), like the game for a component.
    let tw = gui.visual_width(msg);
    gui.text(q, msg, (cx - tw / 2) as f32, y as f32, color, true, 0);
}

/// Mouse cursor shape requested by the interface during a frame (`allowCursorChanges`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    IBeam,
    NotAllowed,
    ResizeEw,
    ResizeNs,
    ResizeAll,
    /// No cursor at all: the last input is the keyboard.
    Hidden,
}

thread_local! {
    /// Shape wanted for the current frame, asked for and read on the drawing thread.
    static CURSOR: std::cell::Cell<Cursor> = const { std::cell::Cell::new(Cursor::Arrow) };
}

/// Request of a cursor shape for the current frame (the last request wins, but none shows a hidden
/// cursor).
pub fn request_cursor(c: Cursor) {
    if CURSOR.get() != Cursor::Hidden {
        CURSOR.set(c);
    }
}

/// Shape requested since the last call (reset to the arrow).
pub fn take_cursor() -> Cursor {
    CURSOR.take()
}

/// Shape over a button, or any other zone to click: nothing asked for when it is not `hovered`.
pub fn button_cursor(hovered: bool, active: bool) {
    if hovered {
        request_cursor(if active { Cursor::Hand } else { Cursor::NotAllowed });
    }
}

/// Shape over a text field.
pub fn text_cursor(hovered: bool, editable: bool) {
    if hovered {
        request_cursor(if editable { Cursor::IBeam } else { Cursor::NotAllowed });
    }
}

/// Shape over a scroll bar.
pub fn bar_cursor(hovered: bool, can_scroll: bool, dragging: bool) {
    if hovered {
        request_cursor(match (can_scroll, dragging) {
            (false, _) => Cursor::NotAllowed,
            (true, true) => Cursor::ResizeNs,
            (true, false) => Cursor::Hand,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `RUSTCRAFT_OPT_TRANSLATE_PLAIN`: in the game's `en_us`, `fr_fr` and `ar_sa`, every key (and
    /// a missing one) translated with 0 to 3 random plain arguments made of empty strings, `%`,
    /// `%%` and `§` gives the text of the flattened component the interface built before.
    #[test]
    fn plain_translation_matches_the_flattened_component_in_game_languages() {
        let Some(tables) = crate::gui::tests_opt::game_languages(&["en_us", "fr_fr", "ar_sa"]) else { return };
        const PIECES: [&str; 8] = ["", "%", "%%", "%s", "§", "§l", "12", "é"];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let mut with_markers = 0;
        for lang in &tables {
            let mut keys: Vec<&str> = lang.map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            keys.push("missing.key.%s");
            assert!(keys.len() > 5000, "language table too small ({} keys)", keys.len());
            for key in keys {
                let args: Vec<String> =
                    (0..next(4)).map(|_| (0..next(3)).map(|_| PIECES[next(PIECES.len())]).collect()).collect();
                let want = tr_through_component(lang, key, &args);
                assert_eq!(rc_text::translate_plain(lang, key, &args), want, "key {key:?}, arguments {args:?}");
                with_markers += usize::from(lang.map.get(key).is_some_and(|t| t.contains('%')));
            }
        }
        assert!(with_markers > 1000, "too few templates with markers ({with_markers})");
    }

    /// Checkbox label: one line (17 high, text 4 px down) when it fits; cut at the checkbox width
    /// (box included) and at line breaks into two lines (18 high, text 1 px up); a third line is
    /// dropped and the second ends with dots in the message's style, room left for a plain "...".
    #[test]
    fn checkbox_label_wraps_to_two_lines() {
        struct M;
        impl rc_text::Metrics for M {
            fn advance(&self, _font: &str, c: char) -> (f32, f32) {
                (if c == '.' { 2.0 } else { 6.0 }, 1.0)
            }
        }
        let text = |l: &[StyledChar]| l.iter().map(|s| s.c).collect::<String>();
        let plain = rc_text::CharStyle::default();
        let one = Widget::checkbox(&M, 1, (5, 10), true, chars("ab cd"), None, &plain);
        assert_eq!((one.w, one.h), (21 + 30, 17));
        let Kind::Checkbox { checked, lines } = &one.kind else { panic!("checkbox") };
        assert!(*checked);
        assert_eq!(lines.iter().map(|l| text(l)).collect::<Vec<_>>(), ["ab cd"]);
        let two = Widget::checkbox(&M, 1, (0, 0), false, chars("ab\ncd"), None, &plain);
        let Kind::Checkbox { lines, .. } = &two.kind else { panic!("checkbox") };
        assert_eq!((lines.len(), two.h), (2, 18));
        let gold = rc_text::CharStyle { color: Some(0xffaa00), ..Default::default() };
        let cut = checkbox_lines(&M, &chars("ab\ncde\nf"), 60, &gold);
        assert_eq!(cut.iter().map(|l| text(l)).collect::<Vec<_>>(), ["ab", "cd..."]);
        assert_eq!(cut[1][2].style.color, Some(0xffaa00), "dots in the message's style");
        assert_eq!(cut[1][0].style.color, None);
        // Narrower than its label: the lines are cut at the checkbox width, box included.
        let narrow = Widget::checkbox(&M, 1, (0, 0), false, chars("aa bb cc dd ee"), Some(40), &plain);
        let Kind::Checkbox { lines, .. } = &narrow.kind else { panic!("checkbox") };
        assert_eq!((narrow.w, lines.iter().map(|l| text(l)).collect::<Vec<_>>()), (40, vec!["aa bb".into(), "cc d...".to_owned()]));
        assert_eq!((checkbox_text_top(10, 1), checkbox_text_top(10, 2)), (14, 9));
    }

    /// Ctrl + letter types nothing (winit returns "a" without Ctrl, U+0001 with); AltGr (Ctrl + Alt)
    /// types its character; Ctrl + Alt without a character (layout without AltGr) types nothing.
    #[test]
    fn ctrl_letters_type_nothing_but_altgr_does() {
        let (none, ctrl, alt) = (ModifiersState::empty(), ModifiersState::CONTROL, ModifiersState::ALT);
        assert_eq!(keep_typed(Some("a"), Some("a"), none), Some("a"));
        assert_eq!(keep_typed(Some("a"), Some("\u{1}"), ctrl), None);
        assert_eq!(keep_typed(Some("v"), Some("\u{16}"), ctrl), None);
        assert_eq!(keep_typed(Some("V"), Some("\u{16}"), ctrl | ModifiersState::SHIFT), None);
        assert_eq!(keep_typed(Some("@"), Some("@"), ctrl | alt), Some("@"));
        assert_eq!(keep_typed(Some("a"), None, ctrl | alt), None);
        assert_eq!(keep_typed(Some("\u{7f}"), Some("\u{7f}"), none), None);
        assert_eq!(keep_typed(Some("\u{8}"), Some("\u{8}"), none), None);
        // C1 controls are real input: the field keeps them, a C0 control further on is removed.
        assert_eq!(keep_typed(Some("\u{85}"), Some("\u{85}"), none), Some("\u{85}"));
        let mut t = TextField::new(Vec::new());
        t.insert(keep_typed(Some("\u{9f}a\u{1}§"), None, none).unwrap());
        assert_eq!(t.value(), "\u{9f}a");
    }

    #[test]
    fn refused_keystroke_keeps_the_selection() {
        assert_eq!(chat_typed("a\nb§\u{7f}"), Some("ab".to_string()));
        let mut t = TextField::new(Vec::new());
        t.insert("abc");
        t.key(KeyCode::KeyA, ModifiersState::CONTROL);
        if let Some(s) = chat_typed("§") {
            t.insert(&s);
        }
        assert_eq!((t.value(), t.anchor, t.cursor), ("abc".to_string(), 0, 3));
    }

    #[test]
    fn text_field_editing() {
        let mut t = TextField::new(Vec::new());
        t.insert("hello world");
        assert_eq!(t.cursor, 11);
        let none = ModifiersState::empty();
        t.key(KeyCode::Backspace, ModifiersState::CONTROL);
        assert_eq!(t.value(), "hello ");
        t.key(KeyCode::Home, none);
        t.key(KeyCode::ArrowRight, ModifiersState::SHIFT);
        t.key(KeyCode::ArrowRight, ModifiersState::SHIFT);
        t.key(KeyCode::KeyX, ModifiersState::CONTROL);
        assert_eq!(t.value(), "llo ");
        t.key(KeyCode::End, none);
        t.key(KeyCode::KeyV, ModifiersState::CONTROL);
        assert_eq!(t.value(), "llo he");
        t.max_len = 7;
        t.insert("xyz");
        assert_eq!(t.value(), "llo hex");
    }

    #[test]
    fn text_field_counts_utf16_and_sets_raw_values() {
        // Input: 4 UTF-16 units = two emojis; C1 characters allowed, `§` and DEL removed.
        let mut t = TextField::new(Vec::new());
        t.max_len = 4;
        t.insert("😀😀😀");
        assert_eq!(t.value(), "😀😀");
        let mut t = TextField::new(Vec::new());
        t.insert("a\u{85}§\u{7f}\u{1}b");
        assert_eq!(t.value(), "a\u{85}b");
        // Imposed value: nothing filtered, cut in UTF-16, cursor at the end.
        t.max_len = 9;
        t.set_value("§aHello!!\u{1}xyz");
        assert_eq!((t.value().as_str(), t.cursor, t.anchor), ("§aHello!!", 9, 9));
    }

    #[test]
    fn tab_cycles_and_skips_inactive() {
        let mut p = Panel::new(vec![
            Widget::button(1, 0, 0, 100, "a"),
            Widget::button(2, 0, 24, 100, "b").inactive(),
            Widget::button(3, 0, 48, 100, "c"),
        ]);
        let mut ev = Vec::new();
        let none = ModifiersState::empty();
        p.key(KeyCode::Tab, none, &mut ev);
        assert_eq!(p.focus, Some(0));
        p.key(KeyCode::Tab, none, &mut ev);
        assert_eq!(p.focus, Some(2));
        // At the end: back to the first in the same keystroke (and to the last with Shift).
        p.key(KeyCode::Tab, none, &mut ev);
        assert_eq!(p.focus, Some(0));
        p.key(KeyCode::Tab, ModifiersState::SHIFT, &mut ev);
        assert_eq!(p.focus, Some(2));
        p.key(KeyCode::Tab, none, &mut ev);
        p.key(KeyCode::ArrowDown, none, &mut ev);
        p.key(KeyCode::ArrowDown, none, &mut ev);
        assert_eq!(p.focus, Some(2));
        p.key(KeyCode::Enter, none, &mut ev);
        assert_eq!(ev, vec![Event::Press(3)]);
        assert_eq!(p.clicks, 1);
    }

    /// Arrows without focus: start from the opposite edge of the screen (Up takes the lowest);
    /// "loose" fallback measured between midpoints of the facing edges, not between centres.
    #[test]
    fn arrows_start_from_the_opposite_edge_and_measure_side_midpoints() {
        let none = ModifiersState::empty();
        let mut ev = Vec::new();
        let mut p = Panel::new(vec![Widget::button(1, 0, 0, 100, "top"), Widget::button(2, 0, 100, 100, "bottom")]);
        p.screen = (200, 200);
        p.key(KeyCode::ArrowUp, none, &mut ev);
        assert_eq!(p.focus, Some(1));
        let mut p = Panel::new(vec![
            Widget::new(1, Kind::Button, 0, 0, 20, 20, Vec::new()),
            Widget::new(2, Kind::Button, 100, 30, 10, 10, Vec::new()),
            Widget::new(3, Kind::Button, 25, 30, 400, 10, Vec::new()),
        ]);
        p.screen = (500, 300);
        p.focus_widget(1);
        p.key(KeyCode::ArrowRight, none, &mut ev);
        assert_eq!(p.focus, Some(2));
    }

    /// Click in a field: character from the real widths displayed, Shift extends, double
    /// click takes the word, drag extends the selection.
    #[test]
    fn field_click_uses_glyph_widths_shift_double_click_and_drag() {
        let mut t = TextField::new(Vec::new());
        t.set_value("ii ww ab");
        // Frame at x = 10 (text at x = 14): i = 2, space = 4, w = 6, a/b = 6.
        *t.drawn.borrow_mut() = (0, 4, vec![2.0, 4.0, 8.0, 14.0, 20.0, 24.0, 30.0, 36.0]);
        let mut p = Panel::new(vec![Widget::new(1, Kind::Field(Box::new(t)), 10, 10, 100, 20, Vec::new())]);
        let field = |p: &Panel| match &p.widgets[0].kind {
            Kind::Field(t) => (t.cursor, t.anchor),
            _ => unreachable!(),
        };
        let mut ev = Vec::new();
        p.press((19.5, 15.0), 0, false, &mut ev);
        assert_eq!(field(&p), (2, 2));
        p.last_click = ClickTimer::default();
        p.press((14.0 + 20.0, 15.0), 0, true, &mut ev);
        assert_eq!(field(&p), (5, 2));
        p.release(&mut ev);
        p.last_click = ClickTimer::default();
        // Double click: the two presses 100 ms apart, instants given (never the real clock).
        let first = Instant::now();
        p.press_at((14.0 + 17.0, 15.0), 0, false, first, &mut ev);
        p.press_at((14.0 + 17.0, 15.0), 0, false, first + std::time::Duration::from_millis(100), &mut ev);
        assert_eq!(field(&p), (6, 3));
        p.release(&mut ev);
        p.last_click = ClickTimer::default();
        p.press((14.0, 15.0), 0, false, &mut ev);
        p.motion((14.0 + 31.0, 15.0), &mut ev);
        assert_eq!(field(&p), (7, 0));
        p.release(&mut ev);
        p.motion((14.0, 15.0), &mut ev);
        assert_eq!(field(&p), (7, 0));
    }

    /// A text area follows the mouse only while its bar is held: plain motions leave it where it
    /// is, a press on the bar then a motion scroll it, the release ends it.
    #[test]
    fn text_area_scrolls_only_while_its_bar_is_held() {
        let area = TextArea::new(vec![chars("line"); 20]);
        let mut p = Panel::new(vec![Widget::new(1, Kind::TextArea(Box::new(area)), 10, 10, 100, 50, Vec::new())]);
        let scroll = |p: &Panel| match &p.widgets[0].kind {
            Kind::TextArea(a) => a.scroll,
            _ => unreachable!(),
        };
        let mut ev = Vec::new();
        p.motion((50.0, 20.0), &mut ev);
        p.motion((50.0, 40.0), &mut ev);
        assert_eq!(scroll(&p), 0.0, "motions without the bar held");
        p.press((112.0, 20.0), 0, false, &mut ev);
        p.motion((112.0, 30.0), &mut ev);
        let held = scroll(&p);
        assert!(held > 0.0, "bar held: {held}");
        p.release(&mut ev);
        p.motion((112.0, 40.0), &mut ev);
        p.motion((112.0, 50.0), &mut ev);
        assert_eq!(scroll(&p), held, "bar released");
    }

    /// Focus left on widgets that became inactive: Enter presses nothing and is left unused,
    /// typing and the editing keys leave the field as it was; a slider still toggles its adjust
    /// mode, like the game's.
    #[test]
    fn keyboard_leaves_an_inactive_focused_widget() {
        let none = ModifiersState::empty();
        let mut field = TextField::new(Vec::new());
        field.set_value("abc");
        let slider = Kind::Slider { value: 0.5, steps: 0, adjusting: false };
        let mut p = Panel::new(vec![
            Widget::button(1, 0, 0, 100, "ok"),
            Widget::new(2, Kind::Field(Box::new(field)), 0, 30, 100, 20, Vec::new()),
            Widget::new(3, slider, 0, 60, 100, 20, Vec::new()),
        ]);
        let mut ev = Vec::new();
        p.focus_widget(1);
        p.widgets[0].active = false;
        assert!(!p.key(KeyCode::Enter, none, &mut ev), "Enter left unused");
        p.focus_widget(2);
        p.widgets[1].visible = false;
        p.typed("x", &mut ev);
        p.key(KeyCode::Backspace, none, &mut ev);
        assert_eq!(ev, Vec::new(), "no press, no edit");
        let Kind::Field(t) = &p.widgets[1].kind else { unreachable!() };
        assert_eq!(t.value(), "abc");
        p.focus_widget(3);
        p.widgets[2].active = false;
        let adjusting = |p: &Panel| matches!(p.widgets[2].kind, Kind::Slider { adjusting: true, .. });
        let before = adjusting(&p);
        assert!(p.key(KeyCode::Enter, none, &mut ev));
        assert_eq!(adjusting(&p), !before, "the slider still toggles");
    }

    /// A selection replaced by as many characters is an edit; typing the selected text over
    /// itself changes nothing and says nothing.
    #[test]
    fn typing_over_a_selection_of_the_same_length_is_an_edit() {
        let mut t = TextField::new(Vec::new());
        t.set_value("abc");
        t.anchor = 1;
        t.cursor = 2;
        let mut p = Panel::new(vec![Widget::new(7, Kind::Field(Box::new(t)), 0, 0, 100, 20, Vec::new())]);
        p.focus_widget(7);
        let mut ev = Vec::new();
        p.typed("x", &mut ev);
        assert_eq!(ev, vec![Event::Edit(7)]);
        let Kind::Field(t) = &mut p.widgets[0].kind else { unreachable!() };
        assert_eq!(t.value(), "axc");
        t.anchor = 1;
        t.cursor = 2;
        ev.clear();
        p.typed("x", &mut ev);
        assert_eq!(ev, Vec::new(), "same text");
    }

    /// Hint: dark grey without style, its own colours if it has any; selection outline
    /// white with focus; cumulated widths up to the first character that overflows.
    #[test]
    fn hint_colour_outline_and_visible_widths() {
        assert_eq!(hint_color(&chars("Seed"), 0xffe0_e0e0), 0xff55_5555);
        assert_eq!(hint_color(&chars("§7§oSearch"), 0xffe0_e0e0), 0xffe0_e0e0);
        assert_eq!((selection_outline(true), selection_outline(false)), (0xffff_ffff, 0xff80_8080));
        struct Half;
        impl rc_text::Metrics for Half {
            fn advance(&self, _font: &str, _c: char) -> (f32, f32) {
                (2.5, 1.0)
            }
        }
        // 2.5; 5; 7.5 (rounded 8 > 7: last kept); the useful width is 7. The buffer is emptied first.
        let mut sums = vec![9.0; 5];
        visible_widths(&Half, &chars("abcdef"), 7, &mut sums);
        assert_eq!(sums, vec![2.5, 5.0, 7.5]);
    }

    /// The styled characters of a drawn field are kept between frames and built again when its
    /// text or its colours change; an emptied field draws its hint. Without an installed game or a
    /// GPU: skipped.
    #[test]
    fn drawn_field_characters_follow_text_and_colours() {
        let Some(e) = crate::gui::tests_opt::env() else { return };
        let mut gui = crate::gui::tests_opt::gui(&e, crate::gui::tests_opt::ALL);
        let mut t = TextField::new(chars("hint"));
        let mut draw = |t: &TextField| {
            gui.begin(1600, 900);
            draw_field_blink(&mut gui, &e.queue, t, [0, 0, 100, 20], false, false);
            let shown: Vec<_> = t.styled.borrow().2.iter().map(|c| (c.c, c.style.color)).collect();
            (shown, t.drawn.borrow().2.len())
        };
        t.set_value("ab");
        assert_eq!(draw(&t), (vec![('a', None), ('b', None)], 2));
        t.colors = Some(vec![0x12_3456, 0x65_4321]);
        assert_eq!(draw(&t).0, vec![('a', Some(0x12_3456)), ('b', Some(0x65_4321))], "colours changed");
        t.set_value("abc");
        assert_eq!(draw(&t).0, vec![('a', Some(0x12_3456)), ('b', Some(0x65_4321)), ('c', None)], "text changed");
        t.set_value("");
        assert_eq!(draw(&t).1, 0, "hint: no widths kept");
    }

    /// `RUSTCRAFT_OPT_FIELD_SINGLE_PASS_WIDTHS`: the end of the visible part read from the
    /// cumulated widths is the one the old search finds by measuring again, for texts of narrow,
    /// wide, fractional and bold characters in widths from 0 to past the whole text.
    #[test]
    fn single_pass_visible_end_matches_the_old_search() {
        struct Mixed;
        impl rc_text::Metrics for Mixed {
            fn advance(&self, _font: &str, c: char) -> (f32, f32) {
                (
                    match c {
                        'i' => 2.0,
                        'w' => 6.0,
                        '.' => 1.5,
                        _ => 4.25,
                    },
                    1.0,
                )
            }
        }
        let mut sums = Vec::new();
        for text in ["", "iiii", "w.w.w", "§lbold§r plain i.w", "a.i.w.a.i.w.a.i.w.a.i.w"] {
            let all = chars(text);
            for inner in 0..=80 {
                visible_widths(&Mixed, &all, inner, &mut sums);
                let new = visible_count(&Mixed, &all, inner, &sums, true);
                assert_eq!(new, visible_count(&Mixed, &all, inner, &sums, false), "{text:?} in {inner}");
                if new > 0 {
                    assert_eq!(sums[new - 1].ceil() as i32, rc_text::width(&Mixed, &all[..new]), "{text:?} in {inner}");
                }
            }
        }
    }

    /// Bench (`--ignored`): end of the visible part of a 256-character field, old
    /// search (a full measurement per character added) against a single cumulation; identical
    /// result verified.
    #[test]
    #[ignore = "bench"]
    fn bench_visible_widths() {
        struct M;
        impl rc_text::Metrics for M {
            fn advance(&self, _font: &str, c: char) -> (f32, f32) {
                (if c == 'i' { 2.0 } else { 6.0 }, 1.0)
            }
        }
        let all = chars(&"ai".repeat(128));
        let inner = 1000;
        let n = 2000;
        let t = Instant::now();
        let mut old_end = 0;
        for _ in 0..n {
            old_end = std::hint::black_box(visible_count(&M, &all, inner, &[], false));
        }
        let old = t.elapsed();
        let t = Instant::now();
        let mut new_end = 0;
        let mut sums = Vec::new();
        for _ in 0..n {
            visible_widths(&M, &all, inner, &mut sums);
            new_end = std::hint::black_box(visible_count(&M, &all, inner, &sums, true));
        }
        let new = t.elapsed();
        assert_eq!(old_end, new_end);
        eprintln!("visible end ({old_end} chars): old {:?} / call, cumulative {:?} / call", old / n, new / n);
    }

    /// List: focus taken by a click on an entry or the arrows, handed to a component.
    #[test]
    fn list_takes_focus_from_entry_clicks_and_arrows() {
        let mut p = Panel::new(vec![Widget::button(1, 0, 180, 100, "ok")]);
        let mut l = List::new(0, 0, 200, 100, 100, 20);
        l.entries = vec![Entry { top: 0, h: 20, label: chars("a") }, Entry { top: 20, h: 20, label: chars("b") }];
        p.list = Some(l);
        let mut ev = Vec::new();
        p.press((100.0, 25.0), 0, false, &mut ev);
        assert!(p.list.as_ref().unwrap().focused);
        p.key(KeyCode::Tab, ModifiersState::empty(), &mut ev);
        assert!(!p.list.as_ref().unwrap().focused);
        p.focus = None;
        p.key(KeyCode::ArrowDown, ModifiersState::empty(), &mut ev);
        assert!(p.list.as_ref().unwrap().focused);
    }

    /// List without a chosen entry: Up takes the last one, Down the first.
    #[test]
    fn arrows_enter_a_list_by_the_end_they_come_from() {
        for (k, entry) in [(KeyCode::ArrowUp, 2), (KeyCode::ArrowDown, 0)] {
            let mut p = Panel::new(Vec::new());
            let mut l = List::new(0, 0, 200, 100, 100, 20);
            l.entries = (0..3).map(|i| Entry { top: i * 20, h: 20, label: Vec::new() }).collect();
            p.list = Some(l);
            let mut ev = Vec::new();
            p.key(k, ModifiersState::empty(), &mut ev);
            assert_eq!(ev, vec![Event::Select(entry)]);
        }
    }

    /// Icon buttons: icon centred (20 × 20: 3 px from the edge, not 2); text and icon button
    /// (accessibility welcome): icon at 2 px from the right edge, text bounded before it; no
    /// tooltip without the one given by the screen.
    #[test]
    fn icon_buttons_layout_and_tooltip() {
        assert_eq!(centered_icon((10, 10, 20, 20), (15, 15)), (13, 13));
        assert_eq!(icon_text_layout((0, 50, 150, 20), (16, 16)), (75, [2, 50, 130, 70], (132, 52)));
        assert_eq!(icon_text_layout((0, 50, 150, 20), (15, 15)).2, (133, 53));
        let w = Widget::new(1, Kind::Icon("icon/language", 15), 0, 0, 20, 20, chars("Language"));
        assert!(w.shown_tooltip().is_empty());
    }

    /// Mouse resting on a list drawn by its screen (visible, no tooltip) while the keyboard reaches a
    /// button: the button's tooltip is displayed, under it; hidden once the mouse is the last input.
    /// Two tooltips at once: the one of the button reached by the keyboard.
    #[test]
    fn a_hovered_component_without_tooltip_does_not_hide_the_focused_one() {
        let with_tooltip = |mut w: Widget| {
            w.tooltip = vec![chars("tip")];
            w
        };
        let mut list = Widget::new(1, Kind::Button, 0, 0, 200, 100, Vec::new());
        list.drawn = false;
        let open = with_tooltip(Widget::button(2, 0, 120, 100, "open"));
        let done = with_tooltip(Widget::button(3, 100, 120, 100, "done"));
        let mut p = Panel::new(vec![list, open, done]);
        let on_list = Some((50.0, 50.0));
        assert_eq!(p.at((50.0, 50.0)), Some(0), "list under the mouse");
        p.focus = Some(1);
        p.keyboard = true;
        assert_eq!(p.tooltip_target(on_list), Some((1, false)));
        p.keyboard = false;
        assert_eq!(p.tooltip_target(on_list), None);
        let on_done = Some((150.0, 130.0));
        assert_eq!(p.tooltip_target(on_done), Some((2, true)));
        p.keyboard = true;
        assert_eq!(p.tooltip_target(on_done), Some((1, false)), "both have a tooltip");
        assert_eq!(p.tooltip_target(Some((50.0, 130.0))), Some((1, false)), "nothing is hovered after the keyboard");
        p.widgets[1].visible = false;
        assert_eq!(p.tooltip_target(on_done), None, "focused but hidden");
    }

    /// Highlight, one component at most: under the mouse after the mouse, with the focus after the
    /// keyboard. The mouse left at rest comes back only once more than 7 px away; a press or the wheel
    /// bring it back at once.
    #[test]
    fn the_last_input_chooses_what_is_highlighted() {
        let none = ModifiersState::empty();
        let mut p = Panel::new(vec![Widget::button(1, 0, 0, 100, "a"), Widget::button(2, 0, 40, 100, "b")]);
        let lit = |p: &mut Panel, m: (f32, f32)| {
            p.hover_at(Some(m));
            (0..2).filter(|&i| p.highlighted(i)).collect::<Vec<_>>()
        };
        let mut ev = Vec::new();
        p.focus_widget(1);
        let on_b = (50.0, 50.0);
        p.motion(on_b, &mut ev);
        assert_eq!(lit(&mut p, on_b), [1], "the focus does not show");
        p.key(KeyCode::ShiftLeft, none, &mut ev);
        assert_eq!(lit(&mut p, on_b), [1], "Shift changes nothing");
        p.key(KeyCode::Enter, none, &mut ev);
        assert_eq!(lit(&mut p, on_b), [0], "Enter: what it pressed");
        p.motion((57.0, 50.0), &mut ev);
        assert_eq!(lit(&mut p, (57.0, 50.0)), [0], "7 px: not yet");
        p.motion((57.1, 50.0), &mut ev);
        assert_eq!(lit(&mut p, (57.1, 50.0)), [1]);
        for press in [true, false] {
            p.key(KeyCode::Tab, none, &mut ev);
            assert!(p.keyboard);
            if press {
                p.press(on_b, 0, false, &mut ev);
            } else {
                p.wheel(on_b, 1.0, &mut ev);
            }
            assert_eq!(lit(&mut p, on_b), [1]);
        }
    }

    /// A field reached with the arrows is only highlighted: letters do nothing and the arrows go on.
    /// Enter or Space start the edition, without writing the space. Tab and a click edit at once.
    #[test]
    fn a_field_reached_with_the_arrows_waits_to_be_edited() {
        let none = ModifiersState::empty();
        let panel = || {
            let field = Widget::new(1, Kind::Field(Box::default()), 0, 40, 100, 20, Vec::new());
            let mut p = Panel::new(vec![Widget::button(0, 0, 0, 100, "a"), field, Widget::button(2, 0, 80, 100, "c")]);
            p.screen = (100, 100);
            p.focus_widget(0);
            p
        };
        let text = |p: &Panel| match &p.widgets[1].kind {
            Kind::Field(t) => t.value(),
            _ => unreachable!(),
        };
        let mut ev = Vec::new();
        for start in [KeyCode::Enter, KeyCode::Space] {
            let mut p = panel();
            p.key(KeyCode::ArrowDown, none, &mut ev);
            p.typed("x", &mut ev);
            assert_eq!((p.focus, p.typing(), text(&p)), (Some(1), false, String::new()));
            p.key(start, none, &mut ev);
            if start == KeyCode::Space {
                p.typed(" ", &mut ev);
            }
            p.key(KeyCode::KeyX, none, &mut ev);
            p.typed("x", &mut ev);
            p.key(KeyCode::Space, none, &mut ev);
            p.typed(" ", &mut ev);
            assert_eq!((p.typing(), text(&p)), (true, "x ".to_owned()), "{start:?}");
        }
        let mut p = panel();
        p.key(KeyCode::ArrowDown, none, &mut ev);
        p.key(KeyCode::ArrowDown, none, &mut ev);
        assert_eq!(p.focus, Some(2), "the arrows go through it");
        let mut p = panel();
        p.key(KeyCode::Tab, none, &mut ev);
        assert!(p.typing(), "Tab");
        let mut p = panel();
        p.key(KeyCode::ArrowDown, none, &mut ev);
        p.press((50.0, 50.0), 0, false, &mut ev);
        assert!(p.typing(), "click");
    }

    /// A screen opened with Enter whose first component is a slider: the arrow goes on to the next
    /// component, the value stays. Enter then starts the adjustment.
    #[test]
    fn a_slider_that_has_the_initial_focus_is_not_adjusted_yet() {
        let slider = Kind::Slider { value: 0.5, steps: 0, adjusting: false };
        let adjusted = |p: &Panel| matches!(p.widgets[0].kind, Kind::Slider { adjusting: true, .. });
        let mut p = Panel::new(vec![
            Widget::new(1, slider, 0, 0, 100, 20, Vec::new()),
            Widget::button(2, 110, 0, 100, "b"),
        ]);
        let mut ev = Vec::new();
        p.initial_focus(true);
        assert_eq!((p.focus, adjusted(&p)), (Some(0), false));
        p.key(KeyCode::ArrowRight, ModifiersState::empty(), &mut ev);
        assert_eq!((p.focus, ev.is_empty()), (Some(1), true));
        p.initial_focus(false);
        p.focus_widget(1);
        assert!(adjusted(&p), "focus given by the mouse or Tab");
    }

    /// Wheel over a list with nothing to scroll: it goes to the button under the mouse.
    #[test]
    fn a_list_that_fits_leaves_the_wheel_to_its_buttons() {
        for (content, cycled) in [(50, true), (500, false)] {
            let mut w = Widget::new(1, Kind::Cycle, 0, 0, 100, 20, Vec::new());
            w.in_list = true;
            let mut p = Panel::new(vec![w]);
            let mut l = List::new(0, 0, 200, 100, 100, 20);
            l.content = content;
            p.list = Some(l);
            let mut ev = Vec::new();
            p.wheel((50.0, 10.0), -1.0, &mut ev);
            assert_eq!(ev.contains(&Event::Cycle(1, 1)), cycled, "{content}");
        }
    }

    /// World name typed (its field has the focus) while the mouse rests on the game mode: the tooltip
    /// of the game mode stays at the mouse. Only Tab shows the one of the focus from there, the field
    /// taking the other keys, and a key typed after it does not take it away.
    #[test]
    fn typing_keeps_the_hovered_tooltip_until_tab() {
        let none = ModifiersState::empty();
        for nav in [KeyCode::Tab, KeyCode::ArrowUp, KeyCode::ArrowDown] {
            let name = Widget::new(1, Kind::Field(Box::new(TextField::new(Vec::new()))), 0, 0, 200, 20, Vec::new());
            let mode = Widget::button(2, 0, 40, 200, "mode");
            let other = Widget::button(3, 0, 80, 200, "other");
            let mut p = Panel::new(vec![name, mode, other]);
            for w in &mut p.widgets {
                w.tooltip = vec![chars("tip")];
            }
            p.focus_widget(1);
            let (mouse, mut ev) = ((50.0, 50.0), Vec::new());
            p.motion(mouse, &mut ev);
            for k in [KeyCode::KeyA, KeyCode::ShiftLeft, KeyCode::Backspace, KeyCode::Home, KeyCode::Enter] {
                p.key(k, none, &mut ev);
                p.typed("a", &mut ev);
                assert_eq!(p.tooltip_target(Some(mouse)), Some((1, true)), "{k:?}");
            }
            p.key(nav, none, &mut ev);
            p.focus_widget(1);
            let shown = if nav == KeyCode::Tab { (0, false) } else { (1, true) };
            assert_eq!(p.tooltip_target(Some(mouse)), Some(shown), "{nav:?}");
            p.key(KeyCode::KeyA, none, &mut ev);
            assert_eq!(p.tooltip_target(Some(mouse)), Some(shown), "letter after {nav:?}");
        }
    }

    /// Option reached by the keyboard, then scrolled out of its list by the wheel, the mouse at rest:
    /// its tooltip goes away with its row and no longer hides the one of the option now under the
    /// mouse. The pane of a dialog has no rows: the focused component keeps its tooltip.
    #[test]
    fn a_focused_component_scrolled_out_of_the_list_has_no_tooltip() {
        let widgets = (0..20)
            .map(|k| {
                let mut w = Widget::button(k, 0, 4 + 25 * k as i32, 150, "option");
                w.tooltip = vec![chars("tip")];
                w.in_list = true;
                w
            })
            .collect();
        let mut p = Panel::new(widgets);
        let mut l = List::new(0, 33, 310, 100, 310, 25);
        l.content = 4 + 25 * 20;
        l.row_margin = Some((2, 3));
        p.list = Some(l);
        let mut ev = Vec::new();
        p.key(KeyCode::Tab, ModifiersState::empty(), &mut ev);
        let mouse = (20.0, 50.0);
        assert_eq!(p.tooltip_target(Some(mouse)), Some((0, false)));
        p.wheel(mouse, -4.0, &mut ev);
        assert!(!p.keyboard && p.focus == Some(0), "the wheel leaves the focus");
        assert_eq!(p.at(mouse), Some(2));
        assert_eq!(p.tooltip_target(Some(mouse)), Some((2, true)));
        p.keyboard = true;
        assert_eq!(p.tooltip_target(Some(mouse)), None);
        // The row ends 27 below the top of the content: drawn until then, though the button is not.
        let mut at_scroll = |s: f64| {
            p.list.as_mut().unwrap().set_scroll(s);
            p.tooltip_target(None)
        };
        assert_eq!(at_scroll(27.0), Some((0, false)));
        assert_eq!(at_scroll(28.0), None);
        p.list.as_mut().unwrap().row_margin = None;
        assert_eq!(p.tooltip_target(None), Some((0, false)), "pane of a dialog");
    }

    #[test]
    fn slider_follows_mouse_and_sounds_on_release() {
        let mut p = Panel::new(vec![Widget::new(
            7,
            Kind::Slider { value: 0.0, steps: 0, adjusting: false },
            10,
            10,
            108,
            20,
            Vec::new(),
        )]);
        let mut ev = Vec::new();
        p.press((64.0, 15.0), 0, false, &mut ev);
        assert_eq!(ev, vec![Event::Slide(7, 0.5)]);
        assert_eq!(p.clicks, 0);
        p.motion((500.0, 15.0), &mut ev);
        p.release(&mut ev);
        assert_eq!(ev[1..], [Event::Slide(7, 1.0), Event::SlideEnd(7)]);
        assert_eq!(p.clicks, 1);
    }
}

#[cfg(test)]
#[path = "tests_ecarts_m30/widgets.rs"]
mod tests_ecarts_m30;
