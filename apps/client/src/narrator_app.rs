//! Narrator in the application (`docs/specs/narrator.md`): the screen on top, the moments it is read
//! and what only the application knows (the names of the items, the notification of the option).

use std::time::Instant;

use rc_packets::item::ItemStack;
use rc_text::Component;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::App;
use crate::narrator::{Due, Key, Part, Status, kind_of};
use crate::special::Overlay;

/// Screen on top, the one the narrator reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Chat,
    Container,
    Creative,
    Overlay,
    Death,
    Win,
    Menus,
    Progress,
    Dialog,
    PackScreen,
    Front,
    DebugOptions,
    Switcher,
    PackPrompt,
    Confirm,
}

impl On {
    /// Place among the others: a screen opened from another one is above it.
    fn layer(self, in_world: bool) -> u8 {
        match self {
            On::Front if !in_world => 0,
            On::Chat => 1,
            On::Container | On::Creative => 2,
            On::Overlay => 3,
            On::Death | On::Win => 4,
            On::Menus => 6,
            On::Progress => 7,
            On::Dialog | On::PackScreen => 8,
            On::Front => 9,
            On::DebugOptions | On::Switcher => 10,
            On::PackPrompt => 11,
            On::Confirm => 12,
        }
    }

    /// Its components are made again when it comes back: neither the mouse nor the last reading is
    /// remembered.
    fn made_again(self) -> bool {
        matches!(self, On::Chat | On::Container | On::Creative | On::Overlay | On::Death)
    }
}

impl App {
    /// The screen on top, in the order they are drawn: with its rank among those of its kind, then
    /// which one it is.
    fn narrated(&self) -> Option<(On, Key)> {
        let in_world = self.front.in_world;
        let found = |on: On, depth: u8, kind: u32| Some((on, Key { layer: on.layer(in_world), depth, kind }));
        let dialog = self.exact.dialog.as_ref();
        let menus = self.menus.narrated().filter(|_| self.packs.screen.is_none() && self.progress.screen.is_none());
        if self.chat.confirm.is_some() {
            return found(On::Confirm, 0, 0);
        }
        if self.packs.server.prompting() {
            return found(On::PackPrompt, 0, 0);
        }
        if self.debug.options_open() && dialog.is_none() {
            return found(On::DebugOptions, 0, 0);
        }
        if self.debug.switcher.is_some() {
            return found(On::Switcher, 0, 1);
        }
        // A dialog takes the place of the others, the menus excepted.
        if let Some(d) = dialog
            && menus.is_none()
        {
            return found(On::Dialog, d.narrated(), kind_of(&format!("{:?}", d.dialog.title)));
        }
        if let Some(p) = &self.packs.screen {
            let above = p.narrated();
            return found(On::PackScreen, u8::from(above.is_some()), above.map_or(0, |k| k.max(1)));
        }
        let front = self.front.narrated();
        if let Some((depth, kind)) = front
            && in_world
        {
            return found(On::Front, depth, kind);
        }
        if let Some(s) = &self.progress.screen {
            return found(On::Progress, 0, u32::from(matches!(s, crate::progress_app::Screen::Stats(_))));
        }
        if let Some((depth, kind)) = menus {
            return found(On::Menus, depth, kind);
        }
        if let Some((depth, kind)) = front {
            return found(On::Front, depth, kind);
        }
        if self.win.is_some() {
            return found(On::Win, 0, 1);
        }
        if let Some(depth) = self.death.as_ref().and_then(|d| d.narrated()) {
            return found(On::Death, depth, 0);
        }
        match &self.special.overlay {
            Some(Overlay::Book(b)) => return found(On::Overlay, b.narrated(), 0),
            Some(Overlay::Sign(_)) => return found(On::Overlay, 0, 10),
            Some(Overlay::Op(op)) => return found(On::Overlay, 0, 20 + op.narrated()),
            None => {}
        }
        if self.creative_ui.open {
            return found(On::Creative, 0, u32::MAX);
        }
        if self.screens.open {
            return found(On::Container, 0, self.inventory.container.as_ref().map_or(0, |c| c.window as u32));
        }
        self.chat.is_open().then(|| found(On::Chat, 0, 0)).flatten()
    }

    /// A one-line field of the screen on top takes what is typed: the shortcut of the narrator does
    /// nothing. A field inside something else (dialog, recipe book) does not count, like in the game.
    fn typing_in_a_field(&mut self) -> bool {
        match self.narrated().map(|t| t.0) {
            Some(On::Chat) => true,
            Some(On::Menus) => self.menus.edits_directly(),
            Some(On::Front) => self.front.edits_directly(),
            Some(On::PackScreen) => self.packs.screen.as_ref().is_some_and(|p| p.edits_directly()),
            Some(On::DebugOptions) => {
                self.debug.options_screen.as_ref().is_some_and(|s| s.panel.edits_directly()) // search
            }
            Some(On::Overlay) => match &self.special.overlay {
                Some(Overlay::Book(b)) => b.narrated() == 2,
                Some(Overlay::Op(op)) => op.edits_directly(),
                _ => false,
            },
            Some(On::Creative) => self.creative_ui.typing(&self.data),
            Some(On::Container) => crate::screens_work::names_an_item(&self.inventory),
            _ => false,
        }
    }

    /// Every input, before the screens get it.
    pub(crate) fn narrator_event(&mut self, event: &WindowEvent) {
        let now = Instant::now();
        match event {
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if event.state == ElementState::Pressed => {
                use KeyCode::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Tab};
                if let PhysicalKey::Code(Tab | ArrowLeft | ArrowRight | ArrowUp | ArrowDown) = event.physical_key {
                    self.narrator.note_input(true);
                }
                if self.mods.control_key()
                    && crate::widgets::edit_key(event, self.mods) == Some(KeyCode::KeyB)
                    && self.options.b("narratorHotkey")
                    && self.narrator.available()
                    && !self.typing_in_a_field()
                {
                    Status::step(&mut self.options, 1);
                    self.save_options();
                    self.narrator_changed();
                }
                self.narrator.key_used(now);
            }
            WindowEvent::MouseInput { state, .. } => {
                self.narrator.mouse_button(*state == ElementState::Pressed, now);
            }
            WindowEvent::MouseWheel { .. } => self.narrator.mouse_used(now),
            WindowEvent::CursorMoved { .. } => self.narrator.mouse_moved(now),
            _ => {}
        }
    }

    /// The option changed, by its button or by its shortcut: the new value is said and shown.
    pub(crate) fn narrator_changed(&mut self) {
        let Some(r) = &self.renderer else { return };
        self.narrator.status_changed(&self.options, &r.gui.lang);
        self.menus.narrator_changed(&r.gui, &self.options);
        let text = |key: &str| Component::translate(key, Vec::new());
        let status = Status::of(&self.options);
        let (title, message) = if !self.narrator.available() {
            ("narrator.toast.disabled", Some(text("options.narrator.notavailable")))
        } else if status == Status::Off {
            ("narrator.toast.disabled", None)
        } else {
            ("narrator.toast.enabled", Some(text(status.key())))
        };
        self.toasts.system_keyed(&r.gui, Some(("narrator", 0)), &text(title), message.as_ref(), 5000.0);
    }

    /// Text of the application itself, said at once.
    pub(crate) fn narrate_now(&self, text: &Component) {
        self.narrator.say_now(&self.options, &self.spoken(text));
    }

    fn spoken(&self, text: &Component) -> String {
        self.renderer.as_ref().map_or_else(String::new, |r| rc_text::plain_string(text, &r.gui.lang))
    }

    /// Once per frame, before the drawing: a component is "under the mouse" since the frame before.
    pub(crate) fn narrator_frame(&mut self) {
        if self.renderer.is_some() {
            for (source, text) in std::mem::take(&mut self.chat.told) {
                match source {
                    Some(source) => self.narrator.queue(&self.options, source, &self.spoken(&text)),
                    None => self.narrate_now(&text),
                }
            }
        }
        if let Some(c) = self.cmd.chosen.take() {
            self.narrate_now(&c);
        }
        let voice = self.narrator.available();
        self.menus.voice = voice;
        let focused = self.window_focused();
        let Some(gui) = self.renderer.as_ref().map(|r| &r.gui) else { return };
        if self.front.welcome_speaks(gui, &self.options, voice, focused) {
            let text = crate::widgets::tr(&gui.lang, "accessibility.onboarding.screen.narrator", &[]);
            self.narrator.say_always(&self.options, &text);
        }
        // Under the opaque loading screen nothing is read.
        if self.packs.screens_hidden() {
            return;
        }
        let now = Instant::now();
        let top = self.narrated();
        let changed = match top.map(|t| t.0) {
            Some(On::Front) => self.front.rows_changed(),
            Some(On::Dialog) => self.exact.dialog.as_mut().is_some_and(|d| d.wait_ended()),
            Some(On::DebugOptions) => self.debug.options_filtered(),
            _ => false,
        };
        if changed {
            self.narrator.ask();
        }
        let due = self.narrator.due(top.map(|t| t.1), now);
        if let (Some((on, _)), Some(due)) = (top, due) {
            self.narrate_screen(on, due);
        }
        if top.is_some_and(|t| t.0 == On::Front) {
            if self.front.is_loading() && self.narrator.again(now) {
                self.narrator.ask();
            } else if self.front.shows_connecting() && self.narrator.again(now) {
                self.narrate_now(&Component::translate("narrator.joining", Vec::new()));
            }
        }
    }

    fn narrate_screen(&mut self, on: On, due: Due) {
        let back = due == Due::Whole { back: true };
        // A screen that opens has not been drawn: nothing in it is under the mouse yet.
        let drawn = matches!(due, Due::Changed(_)) || back && !on.made_again();
        let mouse = self.acting_mouse().filter(|_| drawn);
        let focus = self.focus();
        let env = self.hud_env();
        let Some(gui) = self.renderer.as_ref().map(|r| &r.gui) else { return };
        let o = &self.options;
        let items = crate::hud::HotbarItems {
            inv: &self.inventory,
            ids: &self.component_ids,
            data: &self.data,
            infos: &self.data.items,
            names: &self.item_names,
            env: &env,
            pt: 0.0,
        };
        let (enchantments, creative) = (&self.screens.hasher.enchantments, on == On::Creative);
        let tooltip_of = |s: &ItemStack| {
            let advanced = crate::screens::advanced();
            let tip = crate::tooltips::shared_cache::item_tooltip(s, &items, enchantments, gui, advanced, creative, false);
            let line = |l: &Vec<rc_text::StyledChar>| l.iter().map(|c| c.c).collect::<String>();
            tip.lines.iter().skip(1).map(line).collect::<Vec<_>>().join("\n")
        };
        let rules = crate::screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        };
        let name_of = |s: &ItemStack| {
            let view = crate::stack::StackRef {
                stack: s,
                info: self.data.items.get(s.item as usize),
                ids: &self.component_ids,
                data: &self.data,
                hold: crate::stack::Hold::NONE,
            };
            rc_text::plain_string(&crate::tooltips_items::hover_name(&view), &gui.lang)
        };
        let spectator = self.env.game_mode == 3;
        let around =
            crate::slot_narration::Around { focus, mouse, name_of: &name_of, tooltip_of: &tooltip_of, enchantments, spectator };
        self.narrator.read(o, &gui.lang, due, |out| {
            if back && on.made_again() {
                out.forget_last();
            }
            match on {
                On::Chat => {
                    let restricted = self.chat.restricted;
                    let typed = self.chat.input.as_ref().map_or_else(String::new, |i| i.value());
                    narrate_chat(&typed, restricted, out);
                }
                On::Container => {
                    let (inv, book) = (&self.inventory, &self.recipe_book);
                    crate::screens::narration::narrate(gui, inv, book, &rules, &around, out);
                }
                On::Creative => self.creative_ui.narrate(gui, &self.data, &self.inventory, &rules, &around, out),
                On::Overlay => match &mut self.special.overlay {
                    Some(Overlay::Book(b)) => b.narrate(gui, mouse, out),
                    Some(Overlay::Sign(s)) => s.narrate(gui, out),
                    Some(Overlay::Op(op)) => op.narrate(gui, &mut self.cmd, mouse, out),
                    None => {}
                },
                On::Death => {
                    if let Some(d) = &mut self.death {
                        d.narrate(gui, mouse, out);
                    }
                }
                On::Win => {
                    if let Some(w) = &mut self.win {
                        out.title(&[&w.narration(gui)]);
                        out.screen_usage();
                    }
                }
                On::Menus => self.menus.narrate(gui, o, back, out),
                On::Progress => match &mut self.progress.screen {
                    Some(crate::progress_app::Screen::Advancements(a)) => a.narrate(gui, out),
                    Some(crate::progress_app::Screen::Stats(s)) => {
                        s.narrate(gui, &self.progress.stats, &name_of, mouse, out);
                    }
                    None => {}
                },
                On::Dialog => {
                    if let Some(d) = &mut self.exact.dialog {
                        d.narrate(gui, &name_of, out);
                    }
                }
                On::PackScreen => {
                    if let Some(p) = &mut self.packs.screen {
                        p.narrate(gui, out);
                    }
                }
                On::Front => self.front.narrate(gui, o, back, out),
                On::DebugOptions => self.debug.narrate_options(gui, o.i("debugGuiScale"), out),
                // The mode chosen is not said, like in the game.
                On::Switcher => {
                    out.title(&[]);
                    out.screen_usage();
                }
                On::PackPrompt => self.packs.server.narrate_prompt(gui, out),
                On::Confirm => {
                    if let Some(c) = &mut self.chat.confirm {
                        c.narrate(gui, out);
                    }
                }
            }
        });
    }
}

/// The chat: how to use it, then what is typed. Neither the field nor the "Leave Bed" button is read
/// as a component, like in the game.
pub(crate) fn narrate_chat(
    typed: &str,
    restricted: Option<crate::chat::Restriction>,
    out: &mut crate::narrator::Reader<'_>,
) {
    let t = |key: &str| crate::widgets::tr(out.lang, key, &[]);
    let (title, mut usage) = (t("chat_screen.title"), t("chat_screen.usage"));
    if let Some(r) = restricted {
        usage = format!("{usage}. {}", t(r.narration()));
    }
    out.title(&[&title]);
    out.add(Part::Usage, usage);
    if !typed.is_empty() {
        out.nest().tr(Part::Title, "chat_screen.message", &[typed.to_owned()]);
    }
}
