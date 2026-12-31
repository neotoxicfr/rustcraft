//! Clickable and hoverable text (`docs/specs/text.md` § 3.6, `chat.md` § 4): lookup of the
//! style under the mouse, click actions (link with confirmation screen, verified command,
//! suggestion, copy, dialog, custom action), hover tooltips (text, item,
//! entity), system clipboard and browser opening.

use std::time::Instant;

use rc_packets::item::ItemStack;
use rc_text::{Arg, CharStyle, ClickEvent, Component, HoverEvent, StyledChar};
use winit::event::{ElementState, Ime, MouseButton, WindowEvent};

use crate::gui::{Gui, TextContext};
use crate::hotbars::{Names, shown_stack};
use crate::widgets::{Panel, Widget};

mod narration;

/// Style of the character under the abscissa `x` (line frame, origin at the first character),
/// looked up like the game in the line as it is drawn (visual order, Arabic forms).
pub fn style_at<'a>(gui: &Gui, chars: &'a [StyledChar], x: f32) -> Option<&'a CharStyle> {
    style_in(gui, chars, gui.visual_order_of(chars).as_deref(), x)
}

/// `order`: visual order (character, rank of the source character that gives the style); `None`:
/// `chars` as is.
pub(crate) fn style_in<'a>(
    m: &dyn rc_text::Metrics,
    chars: &'a [StyledChar],
    order: Option<&[(char, u32)]>,
    x: f32,
) -> Option<&'a CharStyle> {
    if x < 0.0 {
        return None;
    }
    let n = order.map_or(chars.len(), <[_]>::len);
    let mut acc = 0.0;
    for k in 0..n {
        let (c, st) = match order {
            Some(o) => (o[k].0, &chars[o[k].1 as usize].style),
            None => (chars[k].c, &chars[k].style),
        };
        let (a, bold) = m.advance(&st.font, c);
        acc += if st.bold { a + bold } else { a };
        if x < acc {
            return Some(st);
        }
    }
    None
}

/// Calls to the system (clipboard read, address opening).
#[allow(unsafe_code)]
mod sys {
    #[cfg(windows)]
    mod win {
        #[link(name = "user32")]
        unsafe extern "system" {
            pub fn OpenClipboard(owner: isize) -> i32;
            pub fn GetClipboardData(format: u32) -> isize;
            pub fn CloseClipboard() -> i32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            pub fn GlobalLock(mem: isize) -> *mut u8;
            pub fn GlobalUnlock(mem: isize) -> i32;
        }
        #[link(name = "shell32")]
        unsafe extern "system" {
            pub fn ShellExecuteW(
                hwnd: isize,
                op: *const u16,
                file: *const u16,
                params: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
    }

    /// CF_UNICODETEXT text of the clipboard (empty if unreadable).
    pub fn clipboard() -> String {
        #[cfg(windows)]
        // SAFETY: clipboard opened then closed; the block is locked for the duration of the
        // copy, read up to the final zero (aligned UTF-16, allocated by the system).
        unsafe {
            if win::OpenClipboard(0) == 0 {
                return String::new();
            }
            let mut out = String::new();
            let mem = win::GetClipboardData(13);
            if mem != 0 {
                let p = win::GlobalLock(mem).cast::<u16>();
                if !p.is_null() {
                    let mut n = 0;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    out = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                    win::GlobalUnlock(mem);
                }
            }
            win::CloseClipboard();
            return out;
        }
        // Linux: desktop tools (Wayland then X11), the first one present answers.
        #[cfg(all(unix, not(target_os = "macos")))]
        for cmd in [&["wl-paste", "--no-newline"][..], &["xclip", "-o", "-selection", "clipboard"], &["xsel", "-bo"]] {
            if let Ok(o) = std::process::Command::new(cmd[0]).args(&cmd[1..]).output()
                && o.status.success()
            {
                return String::from_utf8_lossy(&o.stdout).into_owned();
            }
        }
        #[allow(unreachable_code)]
        String::new()
    }

    /// Opening by the system (default browser); false on failure.
    pub fn shell_open(url: &str) -> bool {
        #[cfg(windows)]
        {
            let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
            let (op, file) = (wide("open"), wide(url));
            // SAFETY: zero-terminated UTF-16 strings, alive during the call.
            let r = unsafe { win::ShellExecuteW(0, op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
            return r > 32;
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        return std::process::Command::new("xdg-open").arg(url).status().is_ok_and(|s| s.success());
        #[allow(unreachable_code)]
        false
    }
}

/// Text of the system clipboard (empty if unreadable).
pub fn get_clipboard() -> String {
    sys::clipboard()
}

/// Copy to the system clipboard.
pub fn set_clipboard(text: &str) {
    crate::debug_sys::set_clipboard(text);
}

/// Opens `target` with the system, off the main thread. `RUSTCRAFT_NOBROWSER`: opening only
/// logged; unit tests: only recorded.
fn open(kind: &'static str, target: String) {
    #[cfg(test)]
    if tests::record_opening(&target) {
        return;
    }
    if rc_data::env_flag!("RUSTCRAFT_NOBROWSER") {
        eprintln!("{kind}: simulated opening of {target}");
        return;
    }
    std::thread::spawn(move || {
        if !sys::shell_open(&target) {
            eprintln!("{kind}: cannot open {target}");
        }
    });
}

/// Opens what a local file link points to: a file with its default application (screenshot) or a
/// folder in the system explorer (performance profile). Nothing if it is gone.
pub fn open_file(path: &str) {
    if std::path::Path::new(path).exists() {
        open("file", path.to_owned());
    }
}

/// Opens a folder in the system explorer.
pub fn open_dir(dir: &std::path::Path) {
    open("folder", dir.to_string_lossy().into_owned());
}

/// Opens an `http(s)` address in the default browser.
pub fn open_url(url: &str) {
    if rc_text::valid_url(url) {
        open("link", url.to_owned());
    }
}

/// Screen the click comes from (return after confirmation, effect of a command).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Chat,
    Book,
    Death,
    /// Server dialog, and what its action leads to.
    Dialog(crate::dialog::After),
}

/// Accept button of a command to confirm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accept {
    Run,
    Suggest,
    Copy,
}

#[derive(Clone, Debug)]
enum Kind {
    Link(String),
    Command { command: String, key: &'static str, accept: Accept },
}

/// Confirmation screen: link (Yes / Copy / No) or command (accept / back).
pub struct Confirm {
    kind: Kind,
    origin: Origin,
    /// Buttons, by index, placed with the layout.
    panel: Panel,
    opened: Instant,
    /// Content placed at the last draw, kept from one frame to the next.
    layout: Option<Layout>,
}

/// Texts of a confirmation (centered column, spacing 8; buttons 16 lower, spaced by 4), placed for
/// one interface size.
struct Layout {
    /// Texts and interface size it was built for.
    built_for: (TextContext, i32, i32),
    title: Vec<StyledChar>,
    message: Vec<Vec<StyledChar>>,
    warning: Option<Vec<StyledChar>>,
    /// Top of the title.
    top: i32,
}

/// What a [`Layout`] depends on besides the confirmation itself.
fn layout_key(gui: &Gui) -> (TextContext, i32, i32) {
    (gui.text_context(), gui.width as i32, gui.height as i32)
}

impl Layout {
    fn new(kind: &Kind, gui: &Gui, panel: &mut Panel) -> Layout {
        let line = |c: &Component| rc_text::styled_chars(&rc_text::flatten(c, &gui.lang));
        let key = |k: &str| line(&Component::translate(k, Vec::new()));
        let built_for @ (_, w, h) = layout_key(gui);
        let (title, message, warning, labels, bw) = match kind {
            Kind::Link(url) => (
                key("chat.link.confirm"),
                line(&Component::text(url.clone())),
                Some(key("chat.link.warning")),
                vec![key("gui.yes"), key("chat.copy"), key("gui.no")],
                100,
            ),
            Kind::Command { command, key: k, accept } => {
                let mut cmd = Component::text(command.clone());
                cmd.style.color = Some(0xFFFF55);
                let accept = match accept {
                    Accept::Run => "multiplayer.confirm_command.run_command",
                    Accept::Suggest => "multiplayer.confirm_command.suggest_command",
                    Accept::Copy => "chat.copy",
                };
                (
                    key("multiplayer.confirm_command.title"),
                    line(&Component::translate(*k, vec![Arg::Component(cmd)])),
                    None,
                    vec![key(accept), key("gui.back")],
                    150,
                )
            }
        };
        let mut message = rc_text::wrap(gui, &message, (w - 50) as f32);
        message.truncate(15);
        let above_buttons = 9 + 8 + 9 * message.len() as i32 + 8 + warning.as_ref().map_or(0, |_| 9 + 8) + 16;
        let top = (h - (above_buttons + 20)) / 2;
        let n = labels.len() as i32;
        let x0 = (w - (n * bw + (n - 1) * 4)) / 2;
        let y = top + above_buttons;
        for (i, (button, label)) in panel.widgets.iter_mut().zip(labels).enumerate() {
            (button.x, button.y, button.w, button.msg) = (x0 + i as i32 * (bw + 4), y, bw, label);
        }
        Layout { built_for, title, message, warning, top }
    }
}

impl Confirm {
    fn new(kind: Kind, origin: Origin) -> Confirm {
        let buttons = if matches!(kind, Kind::Link(_)) { 3 } else { 2 };
        let button = |i| Widget::new(i, crate::widgets::Kind::Button, 0, 0, 0, 20, Vec::new());
        Confirm { kind, origin, panel: Panel::new((0..buttons).map(button).collect()), opened: Instant::now(), layout: None }
    }

    /// Index of the "no / back" button (Esc), the last one.
    fn back(&self) -> usize {
        self.panel.widgets.len() - 1
    }

    pub(crate) fn hit(&self, m: (f32, f32)) -> Option<usize> {
        self.panel.widgets.iter().position(|b| crate::special::inside(Some(m), b.x, b.y, b.w, b.h))
    }

    /// Button that what the panel returned, or Escape, presses, and whether it clicks (not with Escape).
    fn answer(&self, ev: &[crate::widgets::Event], escape: bool) -> Option<(usize, bool)> {
        match ev.first() {
            Some(crate::widgets::Event::Press(i)) => Some((*i as usize, true)),
            _ => escape.then(|| (self.back(), false)),
        }
    }

    /// Drawing over the game's menu background (blur, then texture): a confirmation is not an
    /// in-game interface.
    pub fn draw(
        &mut self,
        gui: &mut Gui,
        q: &wgpu::Queue,
        mouse: Option<(f32, f32)>,
        backdrop: crate::widgets::MenuBackdrop,
    ) {
        let kept = self.layout.take().filter(|l| l.built_for == layout_key(gui));
        let layout = &*self.layout.insert(kept.unwrap_or_else(|| Layout::new(&self.kind, gui, &mut self.panel)));
        gui.next_layer();
        backdrop.draw(gui);
        let mid = gui.width as i32 / 2;
        let mut y = layout.top;
        crate::widgets::centered(gui, q, &layout.title, mid, y, 0xffff_ffff);
        y += 9 + 8;
        for l in &layout.message {
            crate::widgets::centered(gui, q, l, mid, y, 0xffff_ffff);
            y += 9;
        }
        y += 8;
        if let Some(wn) = &layout.warning {
            crate::widgets::centered(gui, q, wn, mid, y, 0xffff_cccc);
        }
        self.panel.draw(gui, q, mouse, self.opened.elapsed().as_secs_f64());
    }
}

/// Tooltip lines of a hover (text cut at max(W/2, 200); entity only with the advanced
/// tooltips).
pub fn hover_lines(gui: &Gui, h: &HoverEvent, data: &rc_data::VersionData, advanced: bool) -> Vec<Vec<StyledChar>> {
    let line = |c: &Component| rc_text::styled_chars(&rc_text::flatten(c, &gui.lang));
    match h {
        HoverEvent::Text(c) => rc_text::wrap(gui, &line(c), (gui.width / 2.0).floor().max(200.0)),
        HoverEvent::Item { id, count: _, components } => {
            let full = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
            let index = data.registry("minecraft:item").and_then(|r| r.entries.iter().position(|e| *e == full));
            let info = index.and_then(|i| data.items.get(i));
            let comp = |k: &str| {
                components
                    .as_ref()
                    .and_then(|c| rc_data::ids::with_key(&["minecraft:", k], |key| c.get(key)).or_else(|| c.get(k)))
            };
            let custom = comp("custom_name").and_then(rc_text::from_nbt);
            let italic = custom.is_some();
            let (ns, path) = full.split_once(':').unwrap_or(("minecraft", &full));
            let key = info.map(|i| i.name_key.clone()).filter(|k| !k.is_empty());
            let name = custom.or_else(|| comp("item_name").and_then(rc_text::from_nbt)).unwrap_or_else(|| {
                Component::translate(key.unwrap_or_else(|| format!("item.{ns}.{path}")), Vec::new())
            });
            let mut root = Component::text("");
            root.style.color =
                Some([0xff_ffff, 0xff_ff55, 0x55_ffff, 0xff_55ff][info.map_or(0, |i| i.rarity).min(3) as usize]);
            if italic {
                root.style.italic = Some(true);
            }
            root.extra.push(name);
            let mut out = vec![line(&root)];
            if let Some(rc_proto::nbt::Nbt::List(lore)) = comp("lore") {
                for l in lore.iter().filter_map(rc_text::from_nbt) {
                    let mut c = Component::text("");
                    c.style.color = Some(0xAA00AA);
                    c.style.italic = Some(true);
                    c.extra.push(l);
                    out.push(line(&c));
                }
            }
            if advanced {
                let mut c = Component::text(full.clone());
                c.style.color = Some(0x555555);
                out.push(line(&c));
            }
            out
        }
        HoverEvent::Entity { id, uuid, name } => {
            if !advanced {
                return Vec::new();
            }
            let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
            let mut out = Vec::new();
            if let Some(n) = name {
                out.push(line(n));
            }
            let kind = Component::translate(format!("entity.{ns}.{path}"), Vec::new());
            out.push(line(&Component::translate("gui.entity_tooltip.type", vec![Arg::Component(kind)])));
            let h = format!("{uuid:032x}");
            let text = format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]);
            out.push(line(&Component::text(text)));
            out
        }
    }
}

/// What the item shown by a text or by a dialog is drawn and described from.
#[derive(Clone, Copy)]
pub struct ItemTips<'a> {
    pub items: &'a crate::hud::HotbarItems<'a>,
    /// Names of the enchantments (id order).
    pub enchantments: &'a [String],
    /// Registries received from the server, which name the components of the stack.
    pub received: &'a crate::creative::Received,
}

impl ItemTips<'_> {
    /// Stack of an item given in saved form, `None` if the item is unknown.
    pub fn stack(&self, id: &str, count: i32, components: Option<&rc_proto::nbt::Nbt>) -> Option<ItemStack> {
        let names = Names::of(self.items.data, self.received, crate::item_ids::indexed_name_lookups());
        shown_stack(id, count, components, &names)
    }
}

/// Hover tooltip drawn near the mouse: an item has the one it would have in an inventory.
pub fn draw_hover(gui: &mut Gui, q: &wgpu::Queue, h: &HoverEvent, m: (f32, f32), tips: ItemTips<'_>) {
    if let HoverEvent::Item { id, count, components } = h
        && let Some(st) = tips.stack(id, *count, components.as_ref())
    {
        gui.next_layer();
        crate::special::item_tooltip(gui, q, tips.items, tips.enchantments, &st, m, false);
        return;
    }
    let lines = hover_lines(gui, h, tips.items.data, crate::screens::advanced());
    if lines.is_empty() {
        return;
    }
    gui.next_layer();
    crate::widgets::draw_tooltip(gui, q, &lines, (m.0 as i32, m.1 as i32, 0, 0), Some(m));
}

/// Book open for reading (hover tooltips).
pub fn book_of(o: &mut Option<crate::special::Overlay>) -> Option<&mut crate::book::Book> {
    match o {
        Some(crate::special::Overlay::Book(b)) => Some(&mut **b),
        _ => None,
    }
}

/// Top of the interface: tooltips of the chat, the book and the death screen, then the
/// confirmation screen.
#[allow(clippy::too_many_arguments)]
pub fn draw_overlay(
    gui: &mut Gui,
    q: &wgpu::Queue,
    chat: &mut crate::chat::Chat,
    book: Option<&mut crate::book::Book>,
    death: Option<&crate::death::DeathScreen>,
    mouse: Option<(f32, f32)>,
    tips: ItemTips<'_>,
    backdrop: crate::widgets::MenuBackdrop,
) {
    let mouse = chat.test_mouse.or(mouse);
    if let Some(c) = &mut chat.confirm {
        // The screen underneath, no longer drawn by the game, has no say in the mouse's shape.
        crate::widgets::take_cursor();
        c.draw(gui, q, mouse, backdrop);
        return;
    }
    let Some(m) = mouse else { return };
    let hover = chat
        .hover
        .clone()
        .or_else(|| book.and_then(|b| b.style_at(gui, m)).and_then(|s| s.hover))
        .or_else(|| death.and_then(|d| d.cause_style_at(gui, m)).and_then(|s| s.hover));
    if let Some(h) = hover {
        draw_hover(gui, q, &h, m, tips);
    }
}

/// Hand on hovering a clickable text, like the game: action on click in the open chat, the
/// book and the death screen; text to insert into the chat with Shift held.
pub fn clickable_under(
    gui: &Gui,
    chat: &mut crate::chat::Chat,
    book: Option<&mut crate::book::Book>,
    death: Option<&crate::death::DeathScreen>,
    m: (f32, f32),
    shift: bool,
) -> bool {
    if chat.confirm.is_some() {
        return false;
    }
    let style = chat
        .style_at(gui, m)
        .or_else(|| book.and_then(|b| b.style_at(gui, m)))
        .or_else(|| death.and_then(|d| d.cause_style_at(gui, m)));
    style.is_some_and(|s| wants_hand(&s, shift))
}

/// The mouse is for the open chat: no other screen covers it.
fn chat_takes_mouse(open: bool, menu: bool, dialog: bool) -> bool {
    open && !menu && !dialog
}

/// Style that calls for the hand: action on click, or text to insert with Shift.
fn wants_hand(s: &CharStyle, shift: bool) -> bool {
    s.click.is_some() || shift && s.insertion.is_some()
}

/// What a click in the open chat still asks of the application.
#[derive(Debug, PartialEq)]
pub(crate) enum ChatClick {
    Done,
    /// Action of the clicked text.
    Event(ClickEvent),
    /// "Leave Bed" pressed.
    LeaveBed,
}

/// Click at `m` in the open chat, in the game's order: suggestion list (whatever the button), then
/// text of the messages (Shift: its insertion goes to the field, and the click goes on), then
/// "Leave Bed" and the input field, which gets the focus back.
pub(crate) fn click_in_chat(
    cmd: &mut crate::commands::CommandUi,
    chat: &mut crate::chat::Chat,
    bed: &mut crate::bed::Bed,
    gui: &Gui,
    m: (f32, f32),
    left: bool,
    shift: bool,
) -> ChatClick {
    // Only a click something takes counts for the next double click, which wants the same button.
    let now = Instant::now();
    if cmd.click(chat, m) {
        chat.last_click.accept(now, u8::from(!left));
        return ChatClick::Done;
    }
    if !left {
        return ChatClick::Done;
    }
    match chat.style_at(gui, m) {
        Some(CharStyle { insertion: Some(text), .. }) if shift => {
            if chat.insert_text(&text, false) {
                cmd.text_changed(chat);
            }
        }
        Some(CharStyle { click: Some(ev), .. }) if !shift => {
            chat.last_click.accept(now, 0);
            return ChatClick::Event((*ev).clone());
        }
        _ => {}
    }
    if bed.over_button((gui.width, gui.height), m) {
        chat.last_click.accept(now, 0);
        bed.leave_focused = true;
        return ChatClick::LeaveBed;
    }
    if chat.press_field(gui, m, shift, now) {
        bed.leave_focused = false;
    }
    ChatClick::Done
}

/// Opens a confirmation: the chat it comes back to is laid out again, the focus on its field.
pub(crate) fn ask(chat: &mut crate::chat::Chat, bed: &mut crate::bed::Bed, c: Confirm) {
    bed.leave_focused = false;
    chat.confirm = Some(c);
}

impl crate::App {
    /// Inputs of this module, before the others: confirmation screen (everything goes to it), click
    /// on a link of the death screen, mouse and IME of the open chat. True: consumed.
    pub(crate) fn links_window_event(&mut self, event: &WindowEvent) -> bool {
        self.sync_ime();
        // IME composition (common to all fields); the committed text follows the keystroke path.
        if crate::ime::observe(event) {
            return true;
        }
        if self.chat.confirm.is_some() {
            let m = self.chat.test_mouse.or_else(|| self.gui_mouse());
            let mods = self.mods;
            let Some(c) = &mut self.chat.confirm else { return false };
            let Some((ev, escape)) = crate::dialog::buttons_input(&mut c.panel, event, m, mods) else {
                return matches!(event, WindowEvent::Ime(_));
            };
            if let Some((i, click)) = c.answer(&ev, escape) {
                if click {
                    self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
                }
                self.confirm_press(i);
            }
            return true;
        }
        // Death screen: only a link (`open_url`) of the cause is clickable.
        let dialog = self.exact.dialog.is_some();
        if self.death.is_some()
            && !dialog
            && let WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } = event
            && let (Some(r), Some(m)) = (&self.renderer, self.gui_mouse())
            && let Some(d) = &self.death
            && let Some(ev) = d.cause_style_at(&r.gui, m).and_then(|s| s.click)
            && ev.action == "open_url"
        {
            self.click_event(&ev, Origin::Death);
            return true;
        }
        if !chat_takes_mouse(self.chat.is_open(), self.menus.is_open(), dialog) {
            return false;
        }
        if matches!(event, WindowEvent::MouseInput { .. }) {
            self.chat.note_navigation(false);
        }
        match event {
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                if let Some(m) = self.gui_mouse() {
                    self.chat_click_at(m, *button == MouseButton::Left, self.mods.shift_key());
                }
                true
            }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                self.chat.dragging = false;
                true
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.chat.dragging
                    && let Some(r) = &self.renderer
                {
                    let s = f64::from(r.gui.scale);
                    let m = ((position.x / s) as f32, (position.y / s) as f32);
                    self.chat.field_drag(&r.gui, m);
                }
                false
            }
            WindowEvent::Ime(Ime::Commit(t)) => {
                if !self.bed.typing_blocked() && self.chat.type_text(t) {
                    self.cmd.text_changed(&mut self.chat);
                }
                true
            }
            _ => false,
        }
    }

    /// IME input allowed as long as an editable field has focus (`ime.rs`), candidate window
    /// placed on the field's area (pixels = units × scale).
    fn sync_ime(&mut self) {
        let Some(r) = &self.renderer else { return };
        let (allow, area) = crate::ime::window_update(r.gui.scale);
        if let Some(a) = allow {
            r.window.set_ime_allowed(a);
        }
        if let Some([x0, y0, x1, y1]) = area {
            let s = f64::from(r.gui.scale);
            let px = |v: i32| (f64::from(v) * s).round() as i32;
            let len = |v: i32| ((f64::from(v) * s).round() as u32).max(1);
            r.window.set_ime_cursor_area(
                winit::dpi::PhysicalPosition::new(px(x0), px(y0)),
                winit::dpi::PhysicalSize::new(len(x1 - x0), len(y1 - y0)),
            );
        }
    }

    /// Click in the chat screen (`m` in interface units; `left`: with the left button).
    pub(crate) fn chat_click_at(&mut self, m: (f32, f32), left: bool, shift: bool) {
        let Some(r) = &self.renderer else { return };
        match click_in_chat(&mut self.cmd, &mut self.chat, &mut self.bed, &r.gui, m, left, shift) {
            ChatClick::Done => {}
            ChatClick::Event(ev) => self.click_event(&ev, Origin::Chat),
            ChatClick::LeaveBed => self.leave_bed(),
        }
    }

    /// Action of a click on a text.
    pub(crate) fn click_event(&mut self, ev: &ClickEvent, origin: Origin) {
        match ev.action.as_str() {
            "open_url" => {
                if !self.chat.settings.links {
                    return;
                }
                if self.chat.settings.links_prompt {
                    self.ask(Kind::Link(ev.value.clone()), origin);
                } else {
                    open_url(&ev.value);
                }
            }
            "run_command" => {
                let c = ev.value.strip_prefix('/').unwrap_or(&ev.value).to_owned();
                self.run_unattended(&c, origin);
            }
            "suggest_command" => {
                if origin == Origin::Chat && self.chat.insert_text(&ev.value, true) {
                    self.cmd.text_changed(&mut self.chat);
                }
            }
            "copy_to_clipboard" => set_clipboard(&ev.value),
            // Local file (screenshot): produced by the client only, the components
            // received from servers refuse it on reading.
            "open_file" => open_file(&ev.value),
            "show_dialog" => {
                let d = match &ev.nbt {
                    Some(rc_proto::nbt::Nbt::String(id)) => {
                        let short = |s: &str| s.strip_prefix("minecraft:").unwrap_or(s).to_owned();
                        let i = self.exact.dialogs.iter().position(|(k, _)| short(k) == short(id));
                        i.map(|i| rc_client::extra::DialogRef::Registry(i as i32))
                    }
                    Some(n) => Some(rc_client::extra::DialogRef::Inline(n.clone())),
                    None => None,
                };
                if let Some(d) = d {
                    self.show_dialog(d, false);
                }
            }
            // Internal ids handled by the chat screen alone; from another origin (book),
            // the custom action goes to the server like any other.
            "custom" if ev.value == crate::chat::QUEUE_EXPAND && origin == Origin::Chat => self.chat.accept_next(),
            // Restricted chat prompt: restrictions screen over the chat (Esc comes back to it,
            // scroll reset to the bottom as when the game leaves the chat screen).
            "custom" if ev.value == crate::chat::GO_TO_RESTRICTIONS && origin == Origin::Chat => {
                self.chat.reset_scroll();
                self.bed.leave_focused = false;
                self.menus.open(crate::menus::Id::Restrictions, false);
            }
            "custom" => {
                let _ = self.session.link.send_custom_click_action(false, &ev.value, ev.nbt.as_ref());
            }
            // `change_page`: handled by the book; elsewhere no effect.
            _ => {}
        }
    }

    /// Command of a clicked text: sent if it parses without
    /// error, without signable argument and without particular permissions; otherwise confirmation screen.
    pub(crate) fn run_unattended(&mut self, command: &str, origin: Origin) {
        use rc_commands::parse::{Source, signable};
        let input: Vec<char> = std::iter::once('/').chain(command.chars()).collect();
        let (tree, data) = (&self.cmd.tree, &self.cmd.data);
        let full = rc_commands::parse(tree, &input, data, Source { restricted: true, selectors: data.selectors() });
        let issue = if !full.valid(&input) {
            Some(("multiplayer.confirm_command.parse_errors", Accept::Run))
        } else if !signable(tree, &full, &input).is_empty() {
            // From the chat: copy; with no screen to reopen (book, dialog over the world): suggestion
            // in the chat.
            let suggest = match origin {
                Origin::Book => self.cmd.allowed.1,
                Origin::Dialog(after) => {
                    crate::dialog::suggest_allowed(after, self.screen_under_dialog(), self.cmd.allowed.1)
                }
                Origin::Chat | Origin::Death => false,
            };
            let accept = if suggest { Accept::Suggest } else { Accept::Copy };
            Some(("multiplayer.confirm_command.signature_required", accept))
        } else {
            let bare =
                rc_commands::parse(tree, &input, data, Source { restricted: false, selectors: data.selectors() });
            (!bare.valid(&input)).then_some(("multiplayer.confirm_command.permissions_required", Accept::Run))
        };
        match issue {
            None => {
                let _ = self.session.link.send_command(command);
                self.after_command(origin);
            }
            Some((key, accept)) => {
                self.ask(Kind::Command { command: command.to_owned(), key, accept }, origin);
            }
        }
    }

    /// A confirmation takes the place of the screen the click comes from; its first button takes the
    /// focus if the last input was Tab or an arrow.
    fn ask(&mut self, kind: Kind, origin: Origin) {
        let keyboard = match origin {
            Origin::Dialog(_) => self.exact.dialog.as_ref().is_some_and(|d| d.last_input_is_keyboard()),
            Origin::Chat => self.chat.navigated(),
            Origin::Book | Origin::Death => false,
        };
        self.dialog_covered();
        let mut confirm = Confirm::new(kind, origin);
        confirm.panel.initial_focus(keyboard);
        ask(&mut self.chat, &mut self.bed, confirm);
    }

    /// Screen after a sent command: the chat stays open; a book closes; a dialog says which.
    fn after_command(&mut self, origin: Origin) {
        match origin {
            Origin::Book => self.close_overlay(),
            Origin::Dialog(after) => self.dialog_next(after, true),
            Origin::Chat | Origin::Death => {}
        }
    }

    /// Button of the confirmation screen.
    pub(crate) fn confirm_press(&mut self, i: usize) {
        let Some(c) = self.chat.confirm.take() else { return };
        if let (Origin::Dialog(_), Some(d)) = (c.origin, &mut self.exact.dialog) {
            d.note_last_input(c.panel.keyboard);
        }
        match (&c.kind, i) {
            (Kind::Link(url), 0) => open_url(url),
            (Kind::Link(url), 1) => set_clipboard(url),
            (Kind::Command { command, accept, .. }, 0) => match accept {
                Accept::Run => {
                    let _ = self.session.link.send_command(command);
                    self.after_command(c.origin);
                }
                Accept::Copy => {
                    set_clipboard(&format!("/{command}"));
                    if let Origin::Dialog(after) = c.origin {
                        self.dialog_next(after, true);
                    }
                }
                Accept::Suggest => {
                    self.exact.dialog = None;
                    self.close_overlay();
                    self.chat.open("/");
                    self.chat.insert_text(command, false);
                    self.commands_refresh();
                    self.cmd.open(&mut self.chat);
                    self.commands_send();
                    self.keys.clear();
                    self.grab(false);
                }
            },
            _ => {}
        }
        // A link leads to the next screen of the dialog whatever the answer; "Back" of a command
        // leaves the dialog as it was.
        if let (Kind::Link(_), Origin::Dialog(after)) = (&c.kind, c.origin) {
            self.dialog_next(after, true);
        }
    }
}

#[cfg(test)]
#[path = "tests_ecarts_m30/links.rs"]
mod tests_ecarts_m30;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// What the current thread asked the system to open (each test has its own).
        static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Records an opening instead of the system call; always true.
    pub(super) fn record_opening(target: &str) -> bool {
        OPENED.with_borrow_mut(|o| o.push(target.to_owned()));
        true
    }

    /// Openings asked for since the last call.
    pub(crate) fn take_opened() -> Vec<String> {
        OPENED.take()
    }

    /// The confirmation of a link to `url` clicked in the chat.
    pub(crate) fn link_confirmation(url: &str) -> Confirm {
        Confirm::new(Kind::Link(url.to_owned()), Origin::Chat)
    }

    /// A local file link opens a file (screenshot) as well as a folder (the performance profile
    /// link points to the folder of the archive), and nothing once its target is gone.
    #[test]
    fn file_link_opens_a_file_or_a_folder() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join("rc-file-link"));
        std::fs::create_dir_all(&dir).expect("folder");
        let file = dir.join("shot.png");
        std::fs::write(&file, b"x").expect("file");
        let missing = dir.join("gone.png");
        let [dir, file, missing] = [&dir, &file, &missing].map(|p| p.to_string_lossy().into_owned());
        for path in [&dir, &file, &missing] {
            open_file(path);
        }
        assert_eq!(take_opened(), [dir, file]);
    }

    struct Fixed;
    impl rc_text::Metrics for Fixed {
        fn advance(&self, _: &str, c: char) -> (f32, f32) {
            (if c == ' ' { 4.0 } else { 6.0 }, 1.0)
        }
    }

    /// A link confirmation is not an in-game interface: the game's menu background (blur at the
    /// setting, then texture), not the dark gradient of the containers. Without an installed game
    /// or a GPU: skipped (`RUSTCRAFT_OPT_REQUIRE=1`: failure).
    #[test]
    fn link_confirmation_draws_the_menu_background() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        gui.begin(1600, 900);
        let mut c = Confirm::new(Kind::Link("https://example.com".into()), Origin::Chat);
        c.draw(&mut gui, &e.queue, None, crate::widgets::MenuBackdrop { blur: 5, in_world: true });
        assert_eq!(gui.blur_radius(), Some(5));
    }

    /// The content of a confirmation is built once for all its frames, then again for another window
    /// size (the buttons follow) or another language. Same conditions as the test above.
    #[test]
    fn confirmation_content_is_kept_until_the_size_or_the_language_changes() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        let mut c = Confirm::new(Kind::Link("https://example.com".into()), Origin::Chat);
        // First button (place, label) after a frame, and whether the frame built the content: the
        // title of a built content is emptied, so a kept one shows it.
        let mut draw = |gui: &mut Gui, size: (u32, u32)| {
            gui.begin(size.0, size.1);
            c.draw(gui, &e.queue, None, crate::widgets::MenuBackdrop { blur: 5, in_world: true });
            let layout = c.layout.as_mut().expect("drawn");
            let built = !std::mem::take(&mut layout.title).is_empty();
            let button = &c.panel.widgets[0];
            let (at, label) = ((button.x, button.y), button.msg.iter().map(|c| c.c).collect::<String>());
            assert_eq!(c.hit((at.0 as f32, at.1 as f32)), Some(0));
            (built, at, label)
        };
        let (built, at, label) = draw(&mut gui, (1600, 900));
        assert!(built);
        assert_eq!(draw(&mut gui, (1600, 900)), (false, at, label.clone()), "nothing changed: kept");
        let (built, resized, same_label) = draw(&mut gui, (1000, 700));
        assert!(built && resized != at && same_label == label, "the buttons follow the window");
        gui.lang = std::sync::Arc::new(rc_text::Lang::load(
            br#"{"gui.yes": "Oui", "chat.link.confirm": "Ouvrir ?"}"#,
            None,
            None,
        ));
        assert_eq!(draw(&mut gui, (1000, 700)), (true, resized, "Oui".to_owned()));
    }

    #[test]
    fn click_finds_the_style_where_the_rtl_run_is_drawn() {
        // "abc שלום": "של" leads to one link, "ום" to another; the Hebrew run is
        // drawn backwards after "abc", so "ום" on the left. Under the mouse, the style is
        // that of the letter drawn at that spot.
        let st = |s: &str| CharStyle { insertion: Some(s.into()), ..CharStyle::default() };
        let mut chars: Vec<StyledChar> = "abc ".chars().map(|c| StyledChar { c, style: CharStyle::default() }).collect();
        chars.extend("של".chars().map(|c| StyledChar { c, style: st("a") }));
        chars.extend("ום".chars().map(|c| StyledChar { c, style: st("b") }));
        let order = rc_text::bidi::visual(&chars, false).expect("reordered line");
        let at = |o: Option<&[(char, u32)]>, x: f32| {
            style_in(&Fixed, &chars, o, x).and_then(|s| s.insertion.as_deref().map(str::to_owned))
        };
        // "abc" 0..18, space 18..22, "םו" 22..34, "לש" 34..46.
        assert_eq!(at(Some(&order), 1.0), None);
        assert_eq!(at(Some(&order), 23.0).as_deref(), Some("b"));
        assert_eq!(at(Some(&order), 45.0).as_deref(), Some("a"));
        assert_eq!(at(Some(&order), 47.0), None);
        // In logical order, the abscissa 23 fell on "של".
        assert_eq!(at(None, 23.0).as_deref(), Some("a"));
    }

    #[test]
    fn hand_over_clickable_text_and_insertions_with_shift() {
        let click = CharStyle {
            click: Some(std::sync::Arc::new(ClickEvent { action: "open_url".into(), value: "https://a".into(), nbt: None })),
            ..Default::default()
        };
        let insertion = CharStyle { insertion: Some("x".into()), ..Default::default() };
        assert!(wants_hand(&click, false));
        assert!(!wants_hand(&insertion, false) && wants_hand(&insertion, true));
        assert!(!wants_hand(&CharStyle::default(), true));
    }
}
