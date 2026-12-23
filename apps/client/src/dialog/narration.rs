//! What the narrator reads of the server dialogs (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::Reader;
use crate::widgets::tr;

/// Name of an item stack.
pub(crate) type NameOf<'a> = &'a dyn Fn(&ItemStack) -> String;

#[cfg(test)]
impl Screen {
    pub(crate) fn tab_for_tests(&mut self, gui: &Gui) {
        self.key(gui, KeyCode::Tab, None, ModifiersState::empty(), false);
    }
}

impl Screen {
    /// Which of its screens is shown: 0 the dialog, 1 the warning above it, 2 the wait.
    pub(crate) fn narrated(&self) -> u8 {
        if self.warning.is_some() { 1 } else { 2 * u8::from(self.waiting.is_some()) }
    }

    /// The back button of the wait can be used since the last call.
    pub(crate) fn wait_ended(&mut self) -> bool {
        self.waiting.as_mut().is_some_and(|w| std::mem::take(&mut w.ended))
    }

    pub(crate) fn narrate(&mut self, gui: &Gui, name_of: NameOf<'_>, out: &mut Reader<'_>) {
        let t = |key: &str| tr(&gui.lang, key, &[]);
        if let Some(w) = &mut self.warning {
            out.title(&[&t("menu.custom_screen_info.title"), &t("menu.custom_screen_info.contents")]);
            return w.panel.narrate(out, true);
        }
        if let Some(w) = &mut self.waiting {
            out.title(&[&t("gui.waitingForResponse.title")]);
            w.panel.widgets[0].msg = chars(gui, &w.count.label());
            return w.panel.narrate(out, true);
        }
        if self.ui.is_none() {
            self.build(gui);
        }
        self.place(gui.width as i32, gui.height as i32);
        out.title(&[&rc_text::plain_string(&self.dialog.title, &gui.lang)]);
        self.name_components(gui, name_of);
        if let Some(ui) = &self.ui {
            ui.panel.narrate(out, true);
        }
    }

    /// What the components drawn do not say.
    fn name_components(&mut self, gui: &Gui, name_of: NameOf<'_>) {
        let plain = |c: &Component| rc_text::plain_string(c, &gui.lang);
        // Messages in the order of the body, those of the items among them.
        let messages: Vec<&Message> = self
            .dialog
            .body
            .iter()
            .filter_map(|b| match b {
                Body::Text(m) => Some(m),
                Body::Item { description, .. } => description.as_ref(),
            })
            .collect();
        let Some(ui) = &mut self.ui else { return };
        for w in &mut ui.panel.widgets {
            let at = |first: u32| (w.id - first) as usize;
            let (mut label, mut title, mut next) = (None, None, None);
            match w.id {
                WARN => label = Some(tr(&gui.lang, "menu.custom_screen_info.button_narration", &[])),
                INPUT..LABEL => {
                    let Some(control) = self.dialog.inputs.get(at(INPUT)).map(|i| &i.control) else { continue };
                    let Control::Choice { options, label: name, .. } = control else { continue };
                    let chosen = ui.choices[at(INPUT)];
                    let after = choice_label(gui, control, (chosen + 1) % options.len());
                    next = Some(crate::widgets::text_of(&after));
                    // The name is said even when only the value is drawn.
                    let (id, display) = &options[chosen];
                    let value = display.as_ref().map_or_else(|| id.clone(), plain);
                    label = Some(tr(&gui.lang, "options.generic_value", &[plain(name), value]));
                }
                TEXT..ITEM => label = messages.get(at(TEXT)).map(|m| plain(&m.contents)),
                ITEM..MULTI => {
                    let stack = ui.items.get(at(ITEM)).and_then(|i| i.stack.as_ref()?.as_ref());
                    title = Some(tr(&gui.lang, "narration.item", &[stack.map_or_else(String::new, name_of)]));
                }
                MULTI..GRID => {
                    let text = ui.multis.get(at(MULTI)).map_or_else(String::new, |m| m.area.value());
                    title = Some(tr(&gui.lang, "gui.narrate.editBox", &[String::new(), text]));
                }
                _ => continue,
            }
            w.say(|s| (s.label, s.title, s.next) = (label, title, next));
        }
    }
}
