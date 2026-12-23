//! "Errors in currently selected data packs prevented the world from loading": safe mode, or back.

use std::path::PathBuf;

use super::{ConfirmAction, In, Msg, Stage, action_msgs, background, feed, t};
use crate::gui::Gui;
use crate::options::Options;
use crate::widgets::{self, Event, Panel, Widget, chars};

const SAFE_MODE: u32 = 1;
const BACK: u32 = 2;
/// Top of the text.
const TEXT_Y: i32 = 70;

/// Its data packs stopped the opening of a world. Escape does nothing, like in the game.
pub(crate) struct LoadFailure {
    pub panel: Panel,
    size: (i32, i32),
    dir: PathBuf,
}

impl LoadFailure {
    pub fn new(dir: PathBuf) -> LoadFailure {
        LoadFailure { panel: Panel::default(), size: (-1, -1), dir }
    }

    pub(super) fn layout(&mut self, gui: &Gui) {
        let size = (gui.width as i32, gui.height as i32);
        if self.size == size {
            return;
        }
        self.size = size;
        self.panel = buttons(size, &t(gui, "datapackFailure.safeMode"), &t(gui, "gui.back"), self.panel.keyboard);
    }

    pub fn input(&mut self, gui: &Gui, i: &In<'_>) -> Vec<Msg> {
        self.layout(gui);
        let (events, _) = feed(&mut self.panel, i);
        self.answer(&events)
    }

    pub(super) fn answer(&self, events: &[Event]) -> Vec<Msg> {
        if events.contains(&Event::Press(SAFE_MODE)) {
            // Replaced by the reading: the list below is not shown again here.
            vec![Msg::Close, Msg::Open(self.dir.clone(), Stage::SafeMode)]
        } else if events.contains(&Event::Press(BACK)) {
            action_msgs(ConfirmAction::CancelOpen)
        } else {
            Vec::new()
        }
    }

    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, o: &Options, mouse: Option<(f32, f32)>, time: f64) {
        self.layout(gui);
        background(gui, o);
        let w = gui.width as i32;
        let title = chars(&t(gui, "datapackFailure.title"));
        for (k, line) in rc_text::wrap(gui, &title, (w - 50) as f32).iter().enumerate() {
            widgets::centered(gui, q, line, w / 2, TEXT_Y + 9 * k as i32, 0xffff_ffff);
        }
        self.panel.draw(gui, q, mouse, time);
    }
}

/// The two buttons, side by side, at the same height as on the game's error screens.
pub(super) fn buttons((w, h): (i32, i32), safe_mode: &str, back: &str, keyboard: bool) -> Panel {
    let y = h / 6 + 96;
    let mut panel = Panel::new(vec![
        Widget::button(SAFE_MODE, w / 2 - 155, y, 150, safe_mode),
        Widget::button(BACK, w / 2 + 5, y, 150, back),
    ]);
    panel.keyboard = keyboard;
    panel
}
