//! What the narrator reads of the menu screens (`docs/specs/narrator.md` § 7).

use super::{BIND, Id, KEYS, Menus, RESET, Screen, cycle, event_opt, narrator_button, opt_label};
use crate::gui::Gui;
use crate::narrator::Reader;
use crate::options::Options;
use crate::widgets::{Event, Kind, text_of, tr};

impl Menus {
    /// Depth of the screen on top, and which one it is.
    pub(crate) fn narrated(&self) -> Option<(u8, u32)> {
        let top = self.stack.last()?;
        let depth = self.stack.len() as u8;
        if self.roll.is_some() {
            return Some((depth + 1, 0));
        }
        Some((depth, crate::narrator::kind_of(&top.id)))
    }

    /// The narrator option changed by its shortcut: its button follows.
    pub(crate) fn narrator_changed(&mut self, gui: &Gui, o: &Options) {
        let voice = self.voice;
        if let Some(s) = self.stack.last_mut() {
            narrator_button(s, gui, o, voice);
        }
    }

    /// A one-line field of the screen on top takes what is typed.
    pub(crate) fn edits_directly(&self) -> bool {
        self.roll.is_none() && self.stack.last().is_some_and(|s| s.panel.edits_directly())
    }

    /// Reads the screen on top. `back`: it has just come back on top.
    pub(crate) fn narrate(&mut self, gui: &Gui, o: &Options, back: bool, out: &mut Reader<'_>) {
        if let Some(roll) = &self.roll {
            out.title(&[&roll.narration()]);
            out.screen_usage();
            return;
        }
        self.layout(gui, o);
        let world = &self.world;
        let Some(s) = self.stack.last_mut() else { return };
        if back && s.id == Id::Pause {
            // Its components are made again.
            s.panel.forget_hover();
            out.forget_last();
        }
        next_values(s, gui, o);
        if s.id == Id::Keybinds {
            name_keys(s, gui, o);
        }
        if crate::world_options::owns(s.id) {
            return crate::world_options::narrate(s.id, gui, world, &mut s.panel, &text_of(&s.title), out);
        }
        out.title(&[&text_of(&s.title)]);
        s.panel.narrate(out, true);
    }
}

/// Label of the cycle buttons that may be read on their next value.
fn next_values(s: &mut Screen, gui: &Gui, o: &Options) {
    for i in 0..s.panel.widgets.len() {
        let id = s.panel.widgets[i].id;
        if s.panel.widgets[i].kind != Kind::Cycle || !s.panel.may_be_read(i) || id >= BIND {
            continue;
        }
        let Some(opt) = event_opt(s, &Event::Press(id)) else { continue };
        let mut next = o.clone();
        cycle(&mut next, &opt, 1, s.max_scale);
        let label = opt_label(&gui.lang, &next, &opt, None, s.max_scale);
        s.panel.widgets[i].say(|say| say.next = Some(label));
    }
}

/// Key bindings: the buttons say which action they are for.
fn name_keys(s: &mut Screen, gui: &Gui, o: &Options) {
    const KEY_COUNT: u32 = KEYS.len() as u32;
    for w in &mut s.panel.widgets {
        let title = match w.id {
            id if (BIND..BIND + KEY_COUNT).contains(&id) => {
                let key = KEYS[(id - BIND) as usize].0;
                let name = tr(&gui.lang, key, &[]);
                if o.s(&format!("key_{key}")) == "key.keyboard.unknown" {
                    tr(&gui.lang, "narrator.controls.unbound", &[name])
                } else {
                    let button = tr(&gui.lang, "gui.narrate.button", &[text_of(&w.msg)]);
                    tr(&gui.lang, "narrator.controls.bound", &[name, button])
                }
            }
            id if (RESET..RESET + KEY_COUNT).contains(&id) => {
                let name = tr(&gui.lang, KEYS[(id - RESET) as usize].0, &[]);
                tr(&gui.lang, "narrator.controls.reset", &[name])
            }
            _ => continue,
        };
        w.say(|say| say.title = Some(title));
    }
}
