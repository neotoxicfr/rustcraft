//! What the narrator reads of the out-of-world screens (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::{Part, Reader, kind_of};

impl Front {
    /// Place of the screen on top (the worlds have screens of their own between two ranks), and which
    /// one it is.
    pub(crate) fn narrated(&self) -> Option<(u8, u32)> {
        if self.save.is_some() {
            return Some((u8::MAX, 0));
        }
        let depth = (self.stack.len().min(15) * 16) as u8;
        Some(match self.stack.last()? {
            Screen::Title(_) => (depth, 1),
            Screen::Multiplayer(m) => (depth, kind_of(&("servers", m.opening))),
            Screen::Edit(_) => (depth, 2),
            Screen::Direct(_) => (depth, 3),
            Screen::Delete(..) => (depth, 4),
            Screen::Connecting(_) => (depth, 5),
            Screen::Disconnected(..) => (depth, 6),
            Screen::Link(..) => (depth, 7),
            Screen::Loading(_) => (depth, 8),
            Screen::Notice(_) => (depth, 9),
            Screen::Onboarding(_) => (depth, 10),
            Screen::Reconfig(_) => (depth, 11),
            Screen::Symlink(_) => (depth, 12),
            Screen::Solo(s) => {
                let (rank, kind) = s.narrated();
                (depth + rank.min(15), kind)
            }
        })
    }

    /// The welcome screen follows the narrator (its button, its focus); true once its text is to be
    /// said.
    pub(crate) fn welcome_speaks(&mut self, gui: &Gui, o: &Options, voice: bool, window_active: bool) -> bool {
        let Some(Screen::Onboarding(n)) = self.stack.last_mut() else { return false };
        n.set_narrator(gui, o, voice);
        n.speaks(window_active)
    }

    /// A one-line field of the screen on top takes what is typed.
    pub(crate) fn edits_directly(&mut self) -> bool {
        self.save.is_none() && self.panel().is_some_and(|p| p.edits_directly())
    }

    /// The rows of the list of worlds changed since the last call.
    pub(crate) fn rows_changed(&mut self) -> bool {
        match self.stack.last_mut() {
            Some(Screen::Solo(s)) if self.save.is_none() => s.rows_changed(),
            _ => false,
        }
    }

    /// The connection screen is on top.
    pub(crate) fn shows_connecting(&self) -> bool {
        self.save.is_none() && matches!(self.stack.last(), Some(Screen::Connecting(_)))
    }

    /// The loading screen is on top.
    pub(crate) fn is_loading(&self) -> bool {
        self.save.is_none() && matches!(self.stack.last(), Some(Screen::Loading(_)))
    }

    /// Reads the screen on top. `back`: it has just come back on top.
    pub(crate) fn narrate(&mut self, gui: &Gui, o: &Options, back: bool, out: &mut Reader<'_>) {
        if let Some(s) = &mut self.save {
            return s.narrate(gui, o, out);
        }
        self.layout(gui);
        // These screens make their components again when they come back.
        if back
            && !matches!(self.stack.last(), Some(Screen::Solo(_) | Screen::Multiplayer(_) | Screen::Disconnected(..)))
            && let Some(p) = self.panel()
        {
            p.forget_hover();
            out.forget_last();
        }
        let titled = |key: &str, p: &Panel, out: &mut Reader<'_>| {
            out.tr(Part::Title, key, &[]);
            p.narrate(out, true);
        };
        let Some(top) = self.stack.last_mut() else { return };
        match top {
            Screen::Title(t) => titled("narrator.screen.title", &t.panel, out),
            Screen::Multiplayer(m) => m.narrate(out),
            Screen::Edit(e) => e.narrate(out),
            Screen::Direct(d) => d.narrate(out),
            Screen::Delete(c, _) | Screen::Disconnected(c, _) | Screen::Link(c, _) | Screen::Symlink(c) => {
                c.narrate(out)
            }
            Screen::Connecting(c) => {
                out.title(&[]);
                c.panel.narrate(out, true);
            }
            // Only the progress of the integrated server, when there is one.
            Screen::Loading(l) => {
                out.title(&[]);
                if let Some(p) = l.prep.as_ref().filter(|p| p.has_progress()) {
                    out.tr(Part::Title, "loading.progress", &[((p.progress() * 100.0).floor() as i32).to_string()]);
                }
            }
            Screen::Solo(s) => s.narrate(gui, o, out),
            Screen::Notice(n) => n.narrate(out),
            Screen::Onboarding(n) => titled("accessibility.onboarding.screen.title", &n.panel, out),
            Screen::Reconfig(n) => titled("connect.reconfiguring", &n.panel, out),
        }
    }
}
