//! Focus of the bar of three tabs at the top of a menu (`docs/specs/option-menus.md` § 1.10). The bar
//! is the first component of the panel, neither drawn nor read there: Tab and the arrows reach it like
//! the others. Which of its tabs has the focus is known here, and there may be none: the screen can
//! give the bar its focus without any tab getting it.

use winit::keyboard::KeyCode;

use super::{Kind, Panel, Widget, keyboard_input};
use crate::create_world::tab_bar;

/// Component of the panel that stands for the bar.
pub(crate) const TABS: u32 = u32::MAX;
const COUNT: usize = 3;
const HEIGHT: i32 = 24;

#[derive(Default)]
pub(crate) struct TabFocus(Option<usize>);

fn holds(panel: &Panel) -> bool {
    panel.focus.and_then(|i| panel.widgets.get(i)).is_some_and(|w| w.id == TABS)
}

impl TabFocus {
    /// The bar on a screen of this width, to place before the other components.
    pub(crate) fn component(width: i32) -> Widget {
        let (x, tw) = tab_bar(width);
        let mut bar = Widget::new(TABS, Kind::Title, x, 0, COUNT as i32 * tw, HEIGHT, Vec::new());
        bar.drawn = false;
        bar
    }

    /// Tab with the focus.
    pub(crate) fn get(&self, panel: &Panel) -> Option<usize> {
        self.0.filter(|_| holds(panel))
    }

    /// The keyboard reaches the bar: the tab shown gets the focus.
    pub(crate) fn enter(&mut self, panel: &mut Panel, shown: usize) {
        panel.focus_widget(TABS);
        self.0 = Some(shown);
    }

    /// The screen gives its focus to a bar made again (always the first component).
    pub(crate) fn hold(&mut self, panel: &mut Panel) {
        (panel.focus, self.0) = (Some(0), None);
    }

    /// Click on an active tab. Like in the game, the bar loses the focus of its tab when it gets the
    /// one of the screen: only a click on a bar that already has it leaves the focus on the tab.
    pub(crate) fn clicked(&mut self, panel: &mut Panel, i: usize) {
        self.0 = holds(panel).then_some(i);
        panel.focus_widget(TABS);
    }

    /// Tab chosen with Ctrl: the focus follows if it was on a tab, even to one that is inactive.
    pub(crate) fn chosen(&mut self, panel: &mut Panel, k: KeyCode, i: usize) {
        panel.note_key(k);
        if self.get(panel).is_some() {
            self.0 = Some(i);
        }
    }

    /// Key used inside the bar, before the panel gets it: tab that gets the focus, to be shown.
    pub(crate) fn key(
        &mut self,
        panel: &mut Panel,
        k: KeyCode,
        shown: usize,
        active: [bool; COUNT],
    ) -> Option<usize> {
        if !keyboard_input(k) || !holds(panel) {
            return None;
        }
        let to = match (self.0, k) {
            (None, _) => shown,
            (Some(at), KeyCode::ArrowLeft) => (0..at).rev().find(|&i| active[i])?,
            (Some(at), KeyCode::ArrowRight) => (at + 1..COUNT).find(|&i| active[i])?,
            _ => return None,
        };
        panel.note_key(k);
        self.0 = Some(to);
        Some(to)
    }

    /// Input of the panel: the arrows leave the bar from its focused tab, and the tab shown gets the
    /// focus if the bar is reached.
    pub(crate) fn navigate<R>(&mut self, panel: &mut Panel, shown: usize, feed: impl FnOnce(&mut Panel) -> R) -> R {
        let (held, tab) = (holds(panel), self.get(panel));
        let bar = panel.get(TABS).map(|b| (b.x, b.w));
        if let (Some(i), Some(b)) = (tab, panel.get_mut(TABS)) {
            b.w /= COUNT as i32;
            b.x += b.w * i as i32;
        }
        let out = feed(panel);
        if let (Some(rect), Some(b)) = (bar, panel.get_mut(TABS)) {
            (b.x, b.w) = rect;
        }
        if !held && holds(panel) {
            self.0 = Some(shown);
        }
        out
    }
}
