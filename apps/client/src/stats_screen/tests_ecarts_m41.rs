//! Keyboard focus of the statistics and what the narrator says of it (`docs/specs/narrator.md` § 6).
//! Skipped without an installed game and a GPU (`RUSTCRAFT_OPT_REQUIRE=1`: failure).

use winit::keyboard::{KeyCode, ModifiersState};

use super::equivalence_tests::{GameItems, stats_of};
use super::*;
use crate::narrator::Due;
use crate::tests_ecarts_m41::{Ears, KEYBOARD, OPENED, Stage};

/// The three tabs with something in them, seen on a 320 x 240 screen.
struct Seen {
    stage: Stage,
    game: GameItems,
    stats: Stats,
    screen: StatsScreen,
    ears: Ears,
}

impl Seen {
    fn open(keyboard: bool) -> Option<Seen> {
        let (stage, game) = (Stage::new()?, GameItems::load()?);
        let stats = stats_of(&game.frozen_packet());
        let screen = StatsScreen::new(&Stats::default(), false, keyboard);
        Some(Seen { stage, game, stats, screen, ears: Ears::new() })
    }

    fn hear(&mut self, due: Due) -> String {
        let (gui, stats, screen) = (&self.stage.gui, &self.stats, &mut self.screen);
        self.ears.hear(&gui.lang, due, |out| screen.narrate(gui, stats, &|_| String::new(), None, out))
    }

    fn arrive(&mut self) {
        self.screen.sync(&self.stage.gui.lang, &self.stats, &self.game.items());
    }

    fn key(&mut self, k: KeyCode, mods: ModifiersState) -> String {
        self.screen.mods = mods;
        assert!(self.screen.key(&self.stage.gui, k).is_none());
        self.hear(KEYBOARD)
    }

    /// Name of a tab, its rank and how to change it.
    fn tab(&self, key: &str, rank: &str) -> [String; 3] {
        let s = &self.stage;
        let name = s.with("gui.narrate.tab", &[&s.t(key)]);
        [name, s.with("narrator.position.tab", &[rank, "3"]), s.t("narration.tab_navigation.usage")]
    }

    fn row(&self) -> Option<(usize, bool)> {
        self.screen.panel.list.as_ref().and_then(|l| Some((l.selected?, l.focused)))
    }
}

const NONE: ModifiersState = ModifiersState::empty();

fn says(heard: &str, parts: &[String]) {
    for p in parts {
        assert!(heard.contains(p), "{p}\n{heard}");
    }
}

/// Opened with the keyboard, the screen reads its tab first, not "Done". When the statistics come, the
/// bar is made again: it has the focus of the screen but none of its tabs has it, so nothing of it is
/// read before the next key, and nothing is heard, not even a click.
#[test]
fn the_tabs_are_read_first_with_the_keyboard() {
    let Some(mut s) = Seen::open(true) else { return };
    let general = s.tab("stat.generalButton", "1");
    let heard = s.hear(OPENED);
    says(&heard, &general);
    says(&heard, &[s.stage.t("multiplayer.downloadingStats")]);
    s.arrive();
    assert_eq!(s.screen.clicks, 0, "no sound");
    let heard = s.hear(KEYBOARD);
    assert!(!heard.contains(&general[0]) && !heard.contains(&general[2]), "{heard}");
    says(&s.key(KeyCode::Tab, NONE), &general);
    let items = s.tab("stat.itemsButton", "2");
    says(&s.key(KeyCode::ArrowRight, NONE), &items[..2]);
    assert_eq!((s.screen.tab, s.screen.clicks), (1, 1));
    let mobs = s.tab("stat.mobsButton", "3");
    says(&s.key(KeyCode::Tab, ModifiersState::CONTROL), &mobs[..2]);
    s.key(KeyCode::ArrowRight, NONE);
    assert_eq!((s.screen.tab, s.screen.clicks), (2, 2), "nothing after the last tab");
}

/// "Done" loses its focus to the bar when the statistics come.
#[test]
fn the_arrival_takes_the_focus() {
    let Some(mut s) = Seen::open(false) else { return };
    let done = s.stage.with("gui.narrate.button", &[&s.stage.t("gui.done")]);
    let heard = s.key(KeyCode::Tab, ModifiersState::SHIFT);
    says(&heard, std::slice::from_ref(&done));
    s.arrive();
    assert!(!s.hear(KEYBOARD).contains(&done));
    let general = s.tab("stat.generalButton", "1");
    says(&s.key(KeyCode::Tab, ModifiersState::SHIFT), &general);
}

/// The rows come between the tabs and "Done".
#[test]
fn the_rows_take_the_focus_after_the_tabs() {
    let Some(mut s) = Seen::open(false) else { return };
    s.screen.layout(&s.stage.gui);
    s.arrive();
    let last = CUSTOM_STATS.len() - 1;
    s.key(KeyCode::Tab, NONE);
    let heard = s.key(KeyCode::Tab, NONE);
    let rank = s.stage.with("narrator.position.list", &["1", &(last + 1).to_string()]);
    says(&heard, &[rank, s.stage.t("narration.selection.usage")]);
    s.key(KeyCode::ArrowDown, NONE);
    assert_eq!(s.row(), Some((1, true)));
    let done = s.stage.with("gui.narrate.button", &[&s.stage.t("gui.done")]);
    says(&s.key(KeyCode::Tab, NONE), std::slice::from_ref(&done));
    assert_eq!(s.row(), Some((1, false)), "still chosen");
    // Back where it was, then up to the tabs: the row is no longer chosen.
    s.key(KeyCode::Tab, ModifiersState::SHIFT);
    assert_eq!(s.row(), Some((1, true)));
    s.key(KeyCode::ArrowUp, NONE);
    let general = s.tab("stat.generalButton", "1");
    says(&s.key(KeyCode::ArrowUp, NONE), &general[..1]);
    assert_eq!(s.row(), None);
    // From below, the last row.
    s.key(KeyCode::Tab, ModifiersState::SHIFT);
    s.key(KeyCode::ArrowUp, NONE);
    assert_eq!(s.row(), Some((last, true)));
    s.key(KeyCode::ArrowDown, NONE);
    assert_eq!((s.row(), s.screen.panel.focus), (None, Some(1)));
}

/// The first click on a tab shows it without giving it the focus, the second one does.
#[test]
fn a_clicked_tab_gets_the_focus_the_second_time() {
    let Some(mut s) = Seen::open(false) else { return };
    s.key(KeyCode::Tab, ModifiersState::SHIFT);
    s.arrive();
    s.key(KeyCode::Tab, NONE);
    s.key(KeyCode::Tab, NONE);
    let (x, tw) = StatsScreen::tab_bar(s.stage.gui.width as i32);
    let third = ((x + 2 * tw + tw / 2) as f32, 12.0);
    let mut focused = || {
        s.screen.press(&s.stage.gui, third, 0);
        (s.screen.tab, s.screen.tabs.get(&s.screen.panel))
    };
    assert_eq!([focused(), focused()], [(2, None), (2, Some(2))]);
    assert_eq!(s.screen.clicks, 1);
}
