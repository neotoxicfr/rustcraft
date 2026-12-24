//! What the narrator reads of the death screen (`docs/specs/narrator.md` § 7).

use super::{Button, DeathScreen, Gui};
use crate::narrator::Reader;
use crate::widgets::{Panel, Widget, text_of, tr};

impl DeathScreen {
    /// Which of its two screens is shown, `None` once closed.
    pub(crate) fn narrated(&self) -> Option<u8> {
        (!self.hidden).then_some(u8::from(self.confirm.is_some()))
    }

    pub(crate) fn narrate(&mut self, gui: &Gui, mouse: Option<(f32, f32)>, out: &mut Reader<'_>) {
        self.build(gui);
        let active = self.active();
        let Some(b) = &self.built else { return };
        let buttons = |buttons: &[Button; 2], active: [bool; 2], out: &mut Reader<'_>| {
            let widget = |(i, b): (usize, &Button)| {
                let mut w = Widget::button(i as u32, b.x, b.y, b.w, &text_of(&b.label));
                w.active = active[i];
                w
            };
            let mut panel = Panel::new(buttons.iter().enumerate().map(widget).collect());
            panel.hover_at(mouse);
            panel.narrate(out, true);
        };
        match self.confirm {
            Some(delay) => {
                out.title(&[&tr(&gui.lang, "deathScreen.quit.confirm", &[]), ""]);
                buttons(&b.confirm_buttons, [delay <= 0; 2], out);
            }
            // The cause and the score are not read, like in the game.
            None => {
                out.title(&[&text_of(&b.title)]);
                buttons(&b.buttons, [active && self.respawn_active, active], out);
            }
        }
    }
}
