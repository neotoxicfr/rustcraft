//! What the narrator reads of the books (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::Reader;
use crate::widgets::{Extra, Kind, Panel, Widget, tr};

const TITLE: u32 = 1;
const BACK: u32 = 2;

impl Book {
    /// Which of its screens is shown: reading, editing or, above it, signing.
    pub(crate) fn narrated(&self) -> u8 {
        match &self.mode {
            Mode::Read { .. } => 0,
            Mode::Edit { signing, .. } => 1 + u8::from(signing.is_some()),
        }
    }

    pub(crate) fn narrate(&self, gui: &Gui, mouse: Option<(f32, f32)>, out: &mut Reader<'_>) {
        let t = |key: &str| tr(&gui.lang, key, &[]);
        let (w, l) = (gui.width as i32, (gui.width as i32 - 192) / 2);
        let button = |x: i32, w: i32, key: &str| Widget::button(0, x, 196, w, &t(key));
        // The arrows are buttons drawn by their own images.
        let arrow = |id: u32, x: i32, key: &str, visible: bool| {
            let mut a = Widget::new(id, Kind::Button, l + x, 159, 23, 13, crate::widgets::chars(&t(key)));
            a.visible = visible;
            a
        };
        let back = arrow(BACK, 43, "book.page_button.previous", self.page > 0);
        let next = arrow(0, 116, "book.page_button.next", self.has_next());
        let pages = [self.page + 1, self.count().max(1)].map(|n| n.to_string());
        let page = tr(&gui.lang, "book.pageIndicator", &pages);
        let (left, right) = (w / 2 - 100, w / 2 + 2);
        // The page being written keeps the focus.
        let mut page_area = None;
        let widgets = match &self.mode {
            Mode::Read { pages, lectern, can_take } => {
                let text = pages.get(self.page).map_or_else(String::new, |p| rc_text::plain_string(p, &gui.lang));
                out.title(&[&[t("book.view.title"), page, text].join("\n")]);
                let mut widgets = if *lectern && *can_take {
                    vec![button(left, 98, "gui.done"), button(right, 98, "lectern.take_book")]
                } else {
                    vec![button((w - 200) / 2, 200, "gui.done")]
                };
                widgets.extend([next, back]);
                widgets
            }
            Mode::Edit { signing: Some(field), .. } => {
                out.title(&[&t("book.sign.title")]);
                let [x, y, fw, fh] = title_rect(w);
                let field = Widget::new(TITLE, Kind::Field(field.clone()), x, y, fw, fh, Vec::new());
                let mut sign = button(left, 98, "book.finalizeButton");
                sign.active = self.can_sign();
                vec![field.named(t("book.sign.titlebox")), sign, button(right, 98, "gui.cancel")]
            }
            Mode::Edit { area, .. } => {
                out.title(&[&t("book.edit.title"), &page]);
                let text = tr(&gui.lang, "gui.narrate.editBox", &[String::new(), area.value()]);
                let hovered = inside(mouse, area_x(w), AREA_Y, AREA_W, AREA_H);
                page_area = Some(Extra::Text { before: BACK, text, hovered, focused: true });
                vec![back, next, button(left, 98, "book.signButton"), button(right, 98, "gui.done")]
            }
        };
        let mut panel = Panel::new(widgets);
        panel.hover_at(mouse);
        panel.focus_widget(TITLE);
        panel.narrate_among(out, true, page_area.as_slice(), &|_, _| {});
    }
}
