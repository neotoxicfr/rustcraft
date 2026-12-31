//! Narrator (`docs/specs/narrator.md`): who may talk, what is said again, the moments a screen is read,
//! the component chosen in it, the rule of each kind, then the sentences of the screens. The first ones
//! need nothing; those of the screens lay out the real interface, so an installed game and a GPU:
//! skipped without them (`RUSTCRAFT_OPT_REQUIRE=1`: failure). The expected sentences are made of the
//! translation keys, never of the texts of the game.

use std::time::{Duration, Instant};

use rc_text::{Component, Lang};
use winit::keyboard::{KeyCode, ModifiersState};

use crate::create_world::CreateWorld;
use crate::gui::{Gui, tests_opt};
use crate::menus::{Id, Menus};
use crate::narrator::{Due, Key, Narrator, Part, Priority, Reader, Source, Status, Trigger};
use crate::options::{Options, Val};
use crate::widgets::{Extra, Kind, Panel, TabFocus, TextField, Widget, chars, tr};
use crate::world_list::In;

const NONE: ModifiersState = ModifiersState::empty();
pub(crate) const OPENED: Due = Due::Whole { back: false };
const BACK: Due = Due::Whole { back: true };
pub(crate) const KEYBOARD: Due = Due::Changed(Trigger::Keyboard);
pub(crate) const MOUSE: Due = Due::Changed(Trigger::Mouse);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn options(status: i32) -> Options {
    let mut o = Options::default();
    o.set("narrator", Val::I(status));
    o
}

fn key(kind: u32) -> Key {
    Key { layer: 0, depth: 0, kind }
}

/// A narrator in front of one screen, that notes what it would say.
pub(crate) struct Ears(Narrator, Options);

impl Ears {
    pub(crate) fn new() -> Ears {
        let mut n = Narrator::noted(true);
        n.due(Some(key(1)), Instant::now());
        Ears(n, options(1))
    }

    /// What a reading says, nothing being an empty text.
    pub(crate) fn hear(&mut self, lang: &Lang, due: Due, describe: impl FnOnce(&mut Reader<'_>)) -> String {
        self.0.read(&self.1, lang, due, describe);
        match &self.0.heard()[..] {
            [] => String::new(),
            [silence, text] if silence == "--" => text.strip_prefix('!').expect("said at once").to_owned(),
            other => panic!("{other:?}"),
        }
    }

    fn panel(&mut self, lang: &Lang, due: Due, p: &Panel) -> String {
        self.hear(lang, due, |out| p.narrate(out, true))
    }
}

/// Table of the test: each key gives its last word and its arguments.
fn words() -> Lang {
    let entry = |(key, text): &(&str, &str)| format!("\"{key}\":\"{text}\"");
    let table = [
        ("gui.narrate.button", "button(%s)"),
        ("gui.narrate.slider", "slider(%s)"),
        ("gui.narrate.editBox", "field(%s,%s)"),
        ("gui.narrate.tab", "tab(%s)"),
        ("narrator.select", "entry(%s)"),
        ("narrator.position.screen", "element %s/%s"),
        ("narrator.position.list", "row %s/%s"),
        ("narrator.position.object_list", "in row %s/%s"),
        ("narrator.position.tab", "tab %s/%s"),
        ("narrator.screen.usage", "around"),
        ("narration.component_list.usage", "next"),
        ("narration.selection.usage", "arrows"),
        ("narration.tab_navigation.usage", "ctrl"),
        ("narration.button.usage.focused", "enter"),
        ("narration.button.usage.hovered", "click"),
        ("narration.cycle_button.usage.focused", "enter->%s"),
        ("narration.cycle_button.usage.hovered", "click->%s"),
        ("narration.checkbox.usage.focused.check", "enter+"),
        ("narration.checkbox.usage.focused.uncheck", "enter-"),
        ("narration.checkbox.usage.hovered.check", "click+"),
        ("narration.checkbox.usage.hovered.uncheck", "click-"),
        ("narration.slider.usage.focused", "left right"),
        ("narration.slider.usage.focused.keyboard_cannot_change_value", "enter first"),
        ("narration.slider.usage.hovered", "drag"),
        ("options.narrator", "voice"),
        ("options.narrator.off", "off"),
        ("options.narrator.all", "all"),
        ("options.narrator.chat", "chat"),
        ("options.narrator.system", "system"),
    ];
    let json = format!("{{{}}}", table.iter().map(entry).collect::<Vec<_>>().join(","));
    Lang::load(json.as_bytes(), None, None)
}

#[test]
fn the_option_says_who_may_talk() {
    let n = Narrator::noted(true);
    let said = |status: i32, source: Source| {
        n.queue(&options(status), source, "text");
        n.heard() == ["text"]
    };
    let allowed = |status| [Source::Chat, Source::SystemChat, Source::System].map(|s| said(status, s));
    assert_eq!(allowed(0), [false; 3], "off");
    assert_eq!(allowed(1), [true; 3], "all");
    assert_eq!(allowed(2), [true, true, false], "chat");
    assert_eq!(allowed(3), [false, true, true], "system");

    // The text of a screen drops what was waiting, and is said only by the values that read them.
    let at_once = |status| {
        n.say_now(&options(status), "text");
        n.heard()
    };
    assert_eq!(at_once(1), ["--", "!text"]);
    assert_eq!(at_once(3), ["--", "!text"]);
    assert!(at_once(0).is_empty() && at_once(2).is_empty());
    n.say_now(&options(1), "");
    n.queue(&options(1), Source::System, "");
    assert!(n.heard().is_empty(), "empty texts");
    n.clear(&options(0));
    assert!(n.heard().is_empty());
    n.clear(&options(2));
    assert_eq!(n.heard(), ["--"]);
}

#[test]
fn the_new_value_of_the_option_is_always_said() {
    let (n, lang, mut o) = (Narrator::noted(true), words(), options(0));
    let mut next = |dir: i32| {
        Status::step(&mut o, dir);
        n.status_changed(&o, &lang);
        (o.i("narrator"), n.heard().pop().expect("said"))
    };
    let expected = |value, name: &str| (value, format!("!voice : {name}"));
    assert_eq!(
        [next(1), next(1), next(1), next(1)],
        [expected(1, "all"), expected(2, "chat"), expected(3, "system"), expected(0, "off"),]
    );
    assert_eq!(next(-1), expected(3, "system"));
}

#[test]
fn a_text_already_said_is_not_repeated() {
    let (mut ears, lang) = (Ears::new(), words());
    let say = |title: &'static str, usage: Option<&'static str>| {
        move |out: &mut Reader<'_>| {
            out.title(&[title]);
            if let Some(u) = usage {
                out.nest().add(Part::Usage, u);
            }
        }
    };
    assert_eq!(ears.hear(&lang, OPENED, say("Screen", Some("help"))), "Screen. help");
    assert_eq!(ears.hear(&lang, KEYBOARD, say("Screen", Some("help"))), "", "nothing new");
    assert_eq!(ears.hear(&lang, KEYBOARD, say("Screen", Some("other"))), "other");
    assert_eq!(ears.hear(&lang, KEYBOARD, say("Screen", None)), "");
    // Missing from the reading before: said again, though it is the last text of that place.
    assert_eq!(ears.hear(&lang, KEYBOARD, say("Screen", Some("other"))), "other");
    assert_eq!(ears.hear(&lang, BACK, say("Screen", Some("other"))), "Screen. other", "read whole");
    // Several pieces are never recognised.
    let pieces = |out: &mut Reader<'_>| out.add_pieces(Part::Usage, vec!["a".into(), "b".into()]);
    assert_eq!(ears.hear(&lang, KEYBOARD, pieces), "a. b");
    assert_eq!(ears.hear(&lang, KEYBOARD, pieces), "a. b");
}

#[test]
fn the_parts_come_in_order_whatever_the_depth() {
    let (mut ears, lang) = (Ears::new(), words());
    let text = ears.hear(&lang, OPENED, |out| {
        out.add(Part::Usage, "usage");
        let mut inner = out.nest();
        inner.add(Part::Hint, "hint");
        inner.add(Part::Title, "component");
        out.add(Part::Position, "position");
        out.add(Part::Title, "screen");
    });
    assert_eq!(text, "screen. component. position. hint. usage");
}

#[test]
fn a_screen_is_read_when_it_opens_then_after_a_while() {
    let t0 = Instant::now();
    let mut n = Narrator::noted(true);
    let a = Some(key(1));
    assert_eq!(n.due(a, t0), Some(OPENED));
    assert_eq!(n.due(a, t0 + ms(5000)), None, "nothing happened");
    // The mouse: 750 ms after its last move.
    let t = t0 + ms(6000);
    n.mouse_moved(t);
    n.mouse_moved(t + ms(500));
    assert_eq!(n.due(a, t + ms(1250)), None);
    assert_eq!(n.due(a, t + ms(1251)), Some(MOUSE));
    assert_eq!(n.due(a, t + ms(9000)), None, "read once");
    // A key: 200 ms.
    let t = t0 + ms(20_000);
    n.key_used(t);
    assert_eq!(n.due(a, t + ms(200)), None);
    assert_eq!(n.due(a, t + ms(201)), Some(KEYBOARD));
    // What the screen asks for itself does not wait.
    n.ask();
    assert_eq!(n.due(a, t + ms(202)), Some(Due::Changed(Trigger::System)));
    assert_eq!(n.due(a, t + ms(203)), None);
    assert_eq!(n.due(None, t), None);
}

#[test]
fn a_screen_that_opens_is_not_cut_at_once() {
    let t0 = Instant::now();
    let mut n = Narrator::noted(true);
    let a = Some(key(1));
    // Two seconds without the readings of a mouse that moves, a click or a key ends them.
    n.due(a, t0);
    n.mouse_moved(t0);
    assert_eq!(n.due(a, t0 + ms(2000)), None);
    assert_eq!(n.due(a, t0 + ms(2001)), Some(MOUSE));
    let t = t0 + ms(10_000);
    let b = Some(key(2));
    assert_eq!(n.due(b, t), Some(OPENED));
    n.mouse_used(t + ms(10));
    assert_eq!(n.due(b, t + ms(211)), Some(MOUSE));
    // Opened by the keyboard: quiet until the next key or click, however long it is.
    n.note_input(true);
    let t = t0 + ms(20_000);
    assert_eq!(n.due(a, t), Some(OPENED));
    n.mouse_moved(t);
    assert_eq!(n.due(a, t + ms(60_000)), None);
    n.key_used(t + ms(60_000));
    assert_eq!(n.due(a, t + ms(60_201)), Some(KEYBOARD));
    // The release of a mouse button is enough to end the keyboard, and plans nothing.
    n.note_input(true);
    n.mouse_button(false, t + ms(61_000));
    let t = t0 + ms(100_000);
    assert_eq!(n.due(b, t), Some(OPENED));
    n.mouse_moved(t + ms(1000));
    assert_eq!(n.due(b, t + ms(2001)), Some(MOUSE));
}

#[test]
fn a_screen_left_for_another_comes_back() {
    let t0 = Instant::now();
    let mut n = Narrator::noted(true);
    let at = |layer, depth, kind| Some(Key { layer, depth, kind });
    let (list, edit, other) = (at(0, 1, 1), at(0, 2, 2), at(0, 2, 3));
    assert_eq!(n.due(list, t0), Some(OPENED));
    assert_eq!(n.due(edit, t0), Some(OPENED));
    assert_eq!(n.due(other, t0), Some(OPENED), "replaces the one of its rank");
    assert_eq!(n.due(list, t0), Some(BACK));
    assert_eq!(n.due(edit, t0), Some(OPENED), "opened again, not back");
    assert_eq!(n.due(at(4, 0, 1), t0), Some(OPENED), "over them all");
    assert_eq!(n.due(edit, t0), Some(BACK));
    // Every screen closed: all is forgotten.
    n.due(None, t0);
    assert_eq!(n.due(list, t0), Some(OPENED));
}

#[test]
fn what_waits_is_said_every_two_seconds() {
    let t0 = Instant::now();
    let mut n = Narrator::noted(true);
    assert!(!n.again(t0), "no screen");
    n.due(Some(key(1)), t0);
    assert_eq!([0, 2000, 2001, 3000, 4002].map(|t| n.again(t0 + ms(t))), [true, false, true, false, true]);
    n.due(Some(key(2)), t0 + ms(5000));
    assert!(n.again(t0 + ms(5000)), "another screen starts over");
}

#[test]
fn the_focus_then_the_mouse_then_the_focus_again() {
    let (mut ears, lang) = (Ears::new(), words());
    let mut chosen = |items: &[(u64, Priority)]| {
        let mut found = None;
        ears.hear(&lang, KEYBOARD, |out| found = out.choose(items, None));
        found
    };
    use Priority::{Focused, Hovered, None as Nothing};
    assert_eq!(chosen(&[(1, Nothing), (2, Nothing)]), None);
    assert_eq!(chosen(&[(1, Hovered), (2, Focused)]), Some(1), "focus never read");
    assert_eq!(chosen(&[(1, Hovered), (2, Focused)]), Some(0), "then the mouse");
    assert_eq!(chosen(&[(1, Nothing), (2, Focused)]), Some(1), "the focus is alone");
    assert_eq!(chosen(&[(1, Focused), (2, Hovered)]), Some(0), "the focus moved");
}

/// One component alone on its screen, with the focus or under the mouse.
fn alone(w: Widget, focused: bool) -> String {
    let mut p = Panel::new(vec![w]);
    if focused {
        p.focus = Some(0);
    } else {
        p.hover_at(Some((5.0, 5.0)));
    }
    Ears::new().panel(&words(), OPENED, &p)
}

#[test]
fn each_kind_of_component_has_its_sentence() {
    let of = |kind: Kind| Widget::new(1, kind, 0, 0, 100, 20, chars("Name"));
    let both = |w: fn() -> Widget| [alone(w(), true), alone(w(), false)];
    let button = || Widget::button(1, 0, 0, 100, "Name");
    assert_eq!(both(button), ["button(Name). enter", "button(Name). click"]);
    for (checked, sign) in [(false, '+'), (true, '-')] {
        let w = || of(Kind::Checkbox { checked, lines: Vec::new() });
        assert_eq!(alone(w(), true), format!("button(Name). enter{sign}"));
        assert_eq!(alone(w(), false), format!("button(Name). click{sign}"));
    }
    let cycle = || of(Kind::Cycle).saying(|s| s.next = Some("Next".into()));
    assert_eq!(
        [alone(cycle(), true), alone(cycle(), false)],
        ["button(Name). enter->Next", "button(Name). click->Next"]
    );
    let field = || {
        let mut f = TextField::new(Vec::new());
        f.set_value("typed");
        Widget::new(1, Kind::Field(Box::new(f)), 0, 0, 100, 20, Vec::new()).named("Seed")
    };
    assert_eq!(alone(field(), true), "field(Seed,typed)");
    // Its tooltip comes before how to use it; a text on its own is not a component.
    let mut told = button();
    told.tip = "Tip".into();
    assert_eq!(alone(told, false), "button(Name). Tip. click");
    let label = of(Kind::Label { color: 0, centered: false });
    assert_eq!(alone(label, false), "around");
    let mut off = button();
    off.active = false;
    assert_eq!(alone(off, false), "around", "a component that is off is not read");
}

#[test]
fn a_slider_says_whether_the_arrows_change_it() {
    let kind = |adjusting| Kind::Slider { value: 0.5, steps: 0, adjusting };
    let slider = |adjusting: bool| Widget::new(1, kind(adjusting), 0, 0, 100, 20, chars("Volume"));
    assert_eq!(alone(slider(false), true), "slider(Volume). enter first");
    assert_eq!(alone(slider(true), true), "slider(Volume). left right");
    assert_eq!(alone(slider(false), false), "slider(Volume). drag");
}

#[test]
fn the_rank_is_said_among_the_components_that_can_be_used() {
    let button = |i: u32| Widget::button(i, 0, 30 * i as i32, 100, &i.to_string());
    let mut p = Panel::new((0..4).map(button).collect());
    (p.widgets[0].active, p.widgets[2].visible) = (false, false);
    let (mut ears, lang) = (Ears::new(), words());
    assert_eq!(ears.panel(&lang, OPENED, &p), "around");
    p.focus = Some(3);
    assert_eq!(ears.panel(&lang, KEYBOARD, &p), "button(3). element 2/2. next. enter");
    p.hover_at(Some((5.0, 35.0)));
    assert_eq!(ears.panel(&lang, MOUSE, &p), "button(1). element 1/2. click", "no way around with the mouse");
    // The tabs are the first element: the one under the mouse, else the one shown.
    let tabs = |hovered, focused| {
        let names = vec!["A".into(), "B".into()];
        Extra::Tabs { bar: None, names, shown: 0, hovered, focused, hint: "Hint".into() }
    };
    p = Panel::new(vec![button(1)]);
    let heard = |tabs| Ears::new().hear(&lang, OPENED, |out| p.narrate_among(out, true, &[tabs], &|_, _| {}));
    assert_eq!(heard(tabs(Some(1), false)), "tab(B). element 1/2. tab 2/2. Hint");
    // With the focus: how to go from one to the other.
    assert_eq!(heard(tabs(None, true)), "tab(A). element 1/2. tab 1/2. Hint. next. ctrl");
}

/// The focus of the bar of tabs, the keys going through the panel.
#[test]
fn the_tabs_take_the_focus() {
    const ALL: [bool; 3] = [true; 3];
    let mut p = Panel::new(vec![TabFocus::component(427), Widget::button(1, 100, 60, 200, "one")]);
    p.screen = (427, 240);
    let mut tabs = TabFocus::default();
    let press = |tabs: &mut TabFocus, p: &mut Panel, k, shown| {
        let to = tabs.key(p, k, shown, [true, false, true]);
        if to.is_none() {
            tabs.navigate(p, shown, |p| p.key(k, NONE, &mut Vec::new()));
        }
        (to, tabs.get(p))
    };
    // First stop of Tab, on the tab shown; the arrows jump over an inactive tab and end at the last.
    assert_eq!(press(&mut tabs, &mut p, KeyCode::Tab, 0), (None, Some(0)));
    assert_eq!(press(&mut tabs, &mut p, KeyCode::ArrowRight, 0), (Some(2), Some(2)));
    assert_eq!(press(&mut tabs, &mut p, KeyCode::ArrowRight, 2), (None, Some(2)));
    assert_eq!(press(&mut tabs, &mut p, KeyCode::ArrowDown, 2), (None, None));
    assert_eq!(p.focus, Some(1));
    assert_eq!(press(&mut tabs, &mut p, KeyCode::ArrowUp, 2), (None, Some(2)));
    assert_eq!(press(&mut tabs, &mut p, KeyCode::Tab, 2), (None, None));
    // Ctrl moves the focus only if a tab has it.
    tabs.chosen(&mut p, KeyCode::Tab, 1);
    assert_eq!((tabs.get(&p), p.focus), (None, Some(1)));
    // The first click takes the focus from the button, the second one gives it to the tab.
    tabs.clicked(&mut p, 1);
    assert_eq!((tabs.get(&p), p.focus), (None, Some(0)));
    assert_eq!(tabs.key(&mut p, KeyCode::ArrowRight, 1, ALL), Some(1), "from no tab, the one shown");
    tabs.hold(&mut p);
    tabs.clicked(&mut p, 2);
    assert_eq!(tabs.get(&p), Some(2));
    tabs.chosen(&mut p, KeyCode::Digit2, 1);
    assert_eq!(tabs.get(&p), Some(1));
}

/// The real interface with the texts of the game, 320 x 240 units.
pub(crate) struct Stage {
    pub(crate) gui: Gui,
}

impl Stage {
    pub(crate) fn new() -> Option<Stage> {
        let env = tests_opt::env()?;
        let mut gui = tests_opt::gui(&env, tests_opt::ALL);
        gui.begin(1280, 960);
        gui.lang.map.get("narrator.select").expect("texts of the game");
        Some(Stage { gui })
    }

    pub(crate) fn t(&self, key: &str) -> String {
        tr(&self.gui.lang, key, &[])
    }

    pub(crate) fn with(&self, key: &str, args: &[&str]) -> String {
        tr(&self.gui.lang, key, &args.iter().map(|&a| a.to_owned()).collect::<Vec<_>>())
    }

    /// Name and value of an option.
    fn value(&self, name: &str, value: &str) -> String {
        self.with("options.generic_value", &[&self.t(name), &self.t(value)])
    }

    fn button(&self, label: &str) -> String {
        self.with("gui.narrate.button", &[label])
    }

    fn rank(&self, i: u32, n: u32) -> String {
        self.with("narrator.position.screen", &[&i.to_string(), &n.to_string()])
    }

    fn hovered(&self, label: &str, (i, n): (u32, u32)) -> String {
        [self.button(label), self.rank(i, n), self.t("narration.button.usage.hovered")].join(". ")
    }

    fn opened(&self, title: &str) -> String {
        format!("{title}. {}", self.t("narrator.screen.usage"))
    }
}

/// Centre of what is drawn at (x, y), of size (w, h).
fn middle(x: i32, y: i32, w: i32, h: i32) -> Option<(f32, f32)> {
    Some(((x + w / 2) as f32, (y + h / 2) as f32))
}

#[test]
fn the_accessibility_screen_reads_its_narrator_button() {
    let Some(s) = Stage::new() else { return };
    let (mut ears, mut o) = (Ears::new(), options(1));
    let mut menus = Menus::new(Vec::new());
    menus.voice = true;
    menus.open(Id::Accessibility, false);
    let read = |ears: &mut Ears, menus: &mut Menus, o: &Options, due| {
        ears.hear(&s.gui.lang, due, |out| menus.narrate(&s.gui, o, false, out))
    };
    assert_eq!(read(&mut ears, &mut menus, &o, OPENED), s.opened(&s.t("options.accessibility.title")));
    menus.key(&s.gui, &mut o, KeyCode::Tab, NONE);
    let label = |status: &str| s.value("options.narrator", status);
    let next = |status: &str| s.with("narration.cycle_button.usage.focused", &[&label(status)]);
    let first = read(&mut ears, &mut menus, &o, KEYBOARD);
    assert!(first.starts_with(&s.button(&label("options.narrator.all"))), "{first}");
    assert!(first.ends_with(&next("options.narrator.chat")), "{first}");
    // Enter goes to the next value: the application is told, the sentence follows.
    let actions = menus.key(&s.gui, &mut o, KeyCode::Enter, NONE);
    assert!(actions.iter().any(|a| matches!(a, crate::menus::Action::Narrator)), "said and shown");
    assert_eq!(o.i("narrator"), 2);
    let after = read(&mut ears, &mut menus, &o, KEYBOARD);
    assert_eq!(after, [s.button(&label("options.narrator.chat")), next("options.narrator.system")].join(". "));
    // The shortcut changes the option behind its back.
    Status::step(&mut o, 1);
    menus.narrator_changed(&s.gui, &o);
    let after = read(&mut ears, &mut menus, &o, KEYBOARD);
    assert!(after.starts_with(&s.button(&label("options.narrator.system"))), "{after}");
}

#[test]
fn without_a_voice_the_button_is_off() {
    let Some(s) = Stage::new() else { return };
    let mut o = options(0);
    let mut menus = Menus::new(Vec::new());
    menus.open(Id::Accessibility, false);
    menus.key(&s.gui, &mut o, KeyCode::Tab, NONE);
    menus.key(&s.gui, &mut o, KeyCode::Enter, NONE);
    assert_eq!(o.i("narrator"), 0);
    let heard = Ears::new().hear(&s.gui.lang, KEYBOARD, |out| menus.narrate(&s.gui, &o, false, out));
    assert!(!heard.contains(&s.t("options.narrator")), "Tab goes past it: {heard}");
    let label = crate::menus::narrator_label(&s.gui.lang, &o, false);
    assert_eq!(label, s.value("options.narrator", "options.narrator.notavailable"));
}

#[test]
fn the_key_bindings_say_what_they_are_for() {
    let Some(s) = Stage::new() else { return };
    let (mut ears, mut o) = (Ears::new(), options(1));
    o.set("key_key.attack", Val::S("key.keyboard.unknown".into()));
    let mut menus = Menus::new(Vec::new());
    menus.open(Id::Keybinds, false);
    let mut sentence = |menus: &mut Menus, ears: &mut Ears| {
        menus.key(&s.gui, &mut o, KeyCode::Tab, NONE);
        ears.hear(&s.gui.lang, KEYBOARD, |out| menus.narrate(&s.gui, &o, false, out))
    };
    let heard: Vec<String> = (0..40).map(|_| sentence(&mut menus, &mut ears)).collect();
    let jump = s.with("narrator.controls.bound", &[&s.t("key.jump"), &s.button(&s.t("key.keyboard.space"))]);
    let attack = s.with("narrator.controls.unbound", &[&s.t("key.attack")]);
    for expected in [jump, attack] {
        assert!(heard.iter().any(|h| h.contains(&expected)), "{expected}\n{heard:#?}");
    }
}

#[test]
fn the_title_screen_is_read_and_then_its_buttons() {
    let Some(s) = Stage::new() else { return };
    let (mut ears, mut o) = (Ears::new(), options(1));
    let mut front = crate::front::Front::new(Vec::new(), "Player".into());
    front.open_title(&o, false);
    let title = s.t("narrator.screen.title");
    let read = |ears: &mut Ears, front: &mut crate::front::Front, due| {
        ears.hear(&s.gui.lang, due, |out| front.narrate(&s.gui, &options(1), due == BACK, out))
    };
    assert_eq!(read(&mut ears, &mut front, OPENED), s.opened(&title));
    front.key(&s.gui, &mut o, KeyCode::Tab, NONE);
    let first = read(&mut ears, &mut front, KEYBOARD);
    assert!(first.starts_with(&s.button(&s.t("menu.singleplayer"))), "{first}");
    assert!(first.ends_with(&s.t("narration.button.usage.focused")), "{first}");
    assert!(read(&mut ears, &mut front, KEYBOARD).is_empty());
}

/// The first launch: its text is said after some images, once the window is active, then never again.
#[test]
fn the_welcome_talks_once() {
    let Some(s) = Stage::new() else { return };
    let mut o = options(0);
    o.set("onboardAccessibility", Val::B(true));
    let mut front = crate::front::Front::new(Vec::new(), "Player".into());
    front.open_title(&o, true);
    let mut spoken = |voice, active| (0..50).filter(|_| front.welcome_speaks(&s.gui, &o, voice, active)).count();
    assert_eq!(spoken(false, true), 0, "no voice");
    assert_eq!(spoken(true, false), 0, "another window is in front");
    assert_eq!(spoken(true, true), 1);
    assert_eq!(spoken(true, true), 0);
}

#[test]
fn the_servers_say_their_state() {
    use crate::server_list::tests_support::{told_server, told_unreachable};
    let Some(s) = Stage::new() else { return };
    let lang = &s.gui.lang;
    let named = s.with("narrator.select", &["Server"]);
    let motd = s.with("multiplayer.status.motd.narration", &["Hello"]);
    assert_eq!(told_server(lang, None), [&*named, &s.t("multiplayer.status.pinging")].join(". "));
    assert_eq!(told_unreachable(lang), [&*named, &s.t("multiplayer.status.no_connection")].join(". "));
    let version = s.with("multiplayer.status.version.narration", &["1.0"]);
    let other = [&*named, &s.t("multiplayer.status.incompatible"), &version, &motd].join(". ");
    assert_eq!(told_server(lang, Some(false)), other);
    let ping = s.with("multiplayer.status.ping.narration", &["45"]);
    let players = s.with("multiplayer.status.player_count.narration", &["2", "20"]);
    let good = [&*named, &s.t("multiplayer.status.online"), &ping, &motd, &players, "Ann, Bob"].join(". ");
    assert_eq!(told_server(lang, Some(true)), good);
}

#[test]
fn a_world_of_the_local_network_is_announced() {
    let Some(s) = Stage::new() else { return };
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m41-{}", std::process::id())));
    std::fs::create_dir_all(&dir).expect("folder");
    let mut servers = crate::server_list::Multiplayer::new(dir);
    servers.find_world("Hello", "198.51.100.7:25565");
    servers.layout(&s.gui);
    let world = format!("{} Hello", s.t("lanServer.title"));
    let said = servers.worlds_found(&s.gui);
    assert_eq!(said, [s.with("multiplayer.lan.server_found", &[&world])]);
    assert!(servers.worlds_found(&s.gui).is_empty(), "once");
}

#[test]
fn a_world_says_its_name_its_date_and_its_details() {
    let Some(s) = Stage::new() else { return };
    let mut w = crate::world_list::Summary {
        dir: "w".into(),
        id: "w".into(),
        name: "Island".into(),
        last_played: 1_700_000_000_000,
        game_mode: 1,
        hardcore: false,
        commands: false,
        experimental: false,
        version_name: Some(rc_data::game::VERSION.into()),
        series: "main".into(),
        data_version: 0,
        played_version: 0,
        before_anvil: false,
        locked: false,
        corrupted: false,
        icon: None,
        symlink: false,
    };
    let told = |w: &crate::world_list::Summary| crate::world_list::world_info(&s.gui.lang, w);
    let date = crate::world_list::long_date(w.last_played);
    // Shape of the date, whatever the time zone: "Tue Nov 14 22:13:20 2023" in Greenwich.
    let words: Vec<&str> = date.split(' ').collect();
    assert!(matches!(words[..], ["Tue" | "Wed", "Nov", "14" | "15", _, "2023"]), "{date}");
    assert!(words[3].ends_with(":20"), "{date}");
    let plain = told(&w);
    assert!(plain.contains("Island") && plain.contains(&date), "{plain}");
    w.experimental = true;
    assert!(told(&w).ends_with(&format!(". {}", s.t("selectWorld.experimental"))), "{}", told(&w));
    // Open elsewhere: instead of its details, then once more, like in the game.
    (w.locked, w.experimental) = (true, false);
    let locked = s.t("selectWorld.locked");
    assert!(told(&w).ends_with(&format!("{date}, {locked}. {locked}")), "{}", told(&w));
}

#[test]
fn the_creation_of_a_world_starts_with_its_tabs() {
    let Some(s) = Stage::new() else { return };
    let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
    let mut create = CreateWorld::fresh(data);
    let mut ears = Ears::new();
    let first = ears.hear(&s.gui.lang, OPENED, |out| create.narrate(&s.gui, out));
    let name = s.with("gui.narrate.editBox", &[&s.t("selectWorld.enterName"), &s.t("selectWorld.newWorld")]);
    assert!(first.starts_with(&format!("{}. {name}. ", s.t("selectWorld.create"))), "{first}");
    // Second element, the tab bar being the first.
    let ranks: Vec<String> = (4..12).map(|n| s.rank(2, n)).collect();
    assert!(ranks.iter().any(|r| first.contains(r)), "{first}");

    let mut hear = |create: &mut CreateWorld, i: In<'_>| {
        create.input(&s.gui, &i);
        ears.hear(&s.gui.lang, KEYBOARD, |out| create.narrate(&s.gui, out))
    };
    let tab = |key: &str, i: &str| {
        let name = s.with("gui.narrate.tab", &[&s.t(&format!("createWorld.tab.{key}.title"))]);
        (name, s.with("narrator.position.tab", &[i, "3"]))
    };
    let usage = s.t("narration.tab_navigation.usage");
    // Before the name: the bar, on the tab shown.
    let heard = hear(&mut create, In::Key(KeyCode::Tab, ModifiersState::SHIFT));
    let (name, rank) = tab("game", "1");
    assert!(heard.starts_with(&name) && heard.contains(&rank) && heard.ends_with(&usage), "{heard}");
    let heard = hear(&mut create, In::Key(KeyCode::ArrowRight, NONE));
    let (name, rank) = tab("world", "2");
    assert!(heard.starts_with(&name) && heard.contains(&rank), "{heard}");
    // Ctrl + Tab leaves "Cancel" its focus.
    hear(&mut create, In::Key(KeyCode::Tab, ModifiersState::SHIFT));
    let heard = hear(&mut create, In::Key(KeyCode::Tab, ModifiersState::CONTROL));
    assert!(!heard.contains(&usage), "{heard}");
    let heard = Ears::new().hear(&s.gui.lang, KEYBOARD, |out| create.narrate(&s.gui, out));
    assert!(heard.contains(&s.button(&s.t("gui.cancel"))), "{heard}");
}

#[test]
fn the_game_rules_are_read_by_row() {
    let Some(s) = Stage::new() else { return };
    let (mut ears, mut o) = (Ears::new(), options(1));
    let mut menus = Menus::new(Vec::new());
    menus.open(Id::GameRules, false);
    menus.game_rules(vec![("minecraft:keep_inventory".into(), "false".into())]);
    let mut heard = Vec::new();
    for _ in 0..8 {
        menus.key(&s.gui, &mut o, KeyCode::Tab, NONE);
        heard.push(ears.hear(&s.gui.lang, KEYBOARD, |out| menus.narrate(&s.gui, &o, false, out)));
    }
    let search = s.with("gui.narrate.editBox", &[&s.t("gui.game_rule.search"), ""]);
    assert!(heard.iter().any(|h| h.contains(&search)), "{search}\n{heard:#?}");
    let name = s.value("gamerule.minecraft.keep_inventory", "options.off");
    let rule = heard.iter().find(|h| h.contains(&s.button(&name)));
    let rule = rule.unwrap_or_else(|| panic!("{name}\n{heard:#?}"));
    let default = s.with("editGamerule.default", &["false"]);
    assert!(rule.contains(&format!("\n{default}")), "{rule}");
    let next = s.with("narration.cycle_button.usage.focused", &[&s.t("options.on")]);
    assert!(rule.contains(&next), "{rule}");
}

#[test]
fn a_dialog_reads_its_components() {
    let Some(s) = Stage::new() else { return };
    let json = r#"{"type":"minecraft:multi_action","title":"Shop","body":{"type":"plain_message","contents":"Welcome"},
        "inputs":[{"type":"text","key":"name","label":"Name","initial":"Bob"},
        {"type":"single_option","key":"size","label":"Size","options":[{"id":"small"},{"id":"large"}]}],
        "actions":[{"label":"Go"}]}"#;
    let json = serde_json::from_str(json).expect("dialog");
    let dialog =
        crate::dialog::Dialog::parse(&crate::dialog::json_to_nbt(&json), &[], &|_| Vec::new()).expect("dialog");
    let mut screen = crate::dialog::Screen::new(dialog, false);
    let (mut ears, mut heard) = (Ears::new(), Vec::new());
    heard.push(ears.hear(&s.gui.lang, OPENED, |out| screen.narrate(&s.gui, &|_| String::new(), out)));
    for _ in 0..6 {
        screen.tab_for_tests(&s.gui);
        heard.push(ears.hear(&s.gui.lang, KEYBOARD, |out| screen.narrate(&s.gui, &|_| String::new(), out)));
    }
    assert!(heard[0].starts_with("Shop. "), "{heard:#?}");
    let value = |v: &str| s.with("options.generic_value", &["Size", v]);
    let expected = [
        "Welcome".to_owned(),
        s.with("gui.narrate.editBox", &["Name", "Bob"]),
        s.button(&value("small")),
        s.with("narration.cycle_button.usage.focused", &[&value("large")]),
        s.button("Go"),
        s.button(&s.t("menu.custom_screen_info.button_narration")),
    ];
    for e in expected {
        assert!(heard.iter().any(|h| h.contains(&e)), "{e}\n{heard:#?}");
    }
}

#[test]
fn the_death_screen_waits_for_its_buttons() {
    let Some(s) = Stage::new() else { return };
    let mut death = crate::death::DeathScreen::new(Some(Component::text("Cause")), false, 3);
    let mut ears = Ears::new();
    let mut read = |death: &mut crate::death::DeathScreen, due, mouse| {
        ears.hear(&s.gui.lang, due, |out| death.narrate(&s.gui, mouse, out))
    };
    // The cause and the score are not said.
    assert_eq!(read(&mut death, OPENED, None), s.opened(&s.t("deathScreen.title")));
    let respawn = middle(s.gui.width as i32 / 2 - 100, s.gui.height as i32 / 4 + 72, 200, 20);
    assert_eq!(read(&mut death, MOUSE, respawn), "", "its buttons are off at first");
    (0..20).for_each(|_| death.tick());
    assert_eq!(read(&mut death, MOUSE, respawn), s.hovered(&s.t("deathScreen.respawn"), (1, 2)));
}

#[test]
fn books_are_read_with_their_pages() {
    use crate::book::Book;
    let Some(s) = Stage::new() else { return };
    let gui = &s.gui;
    let hear = |b: &Book, mouse| Ears::new().hear(&gui.lang, OPENED, |out| b.narrate(gui, mouse, out));
    let page = |n: &str, of: &str| s.with("book.pageIndicator", &[n, of]);
    let read = Book::read(vec![Component::text("Once"), Component::text("Then")]);
    assert_eq!(hear(&read, None), s.opened(&format!("{}\n{}\nOnce", s.t("book.view.title"), page("1", "2"))));
    // Written: the page has the focus.
    let mut written = Book::edit(vec!["Dear".into()], 0, "me".into());
    let text = s.with("gui.narrate.editBox", &["", "Dear"]);
    let heard = hear(&written, None);
    assert!(heard.starts_with(&format!("{}. {}. {text}. ", s.t("book.edit.title"), page("1", "1"))), "{heard}");
    // Signed: the field of the title.
    let x = (gui.width / 2.0 - 50.0, 206.0);
    written.press(gui, x, 0, false);
    assert_eq!(written.narrated(), 2, "signing");
    let field = s.with("gui.narrate.editBox", &[&s.t("book.sign.titlebox"), ""]);
    let heard = hear(&written, None);
    assert!(heard.starts_with(&format!("{}. {field}. ", s.t("book.sign.title"))), "{heard}");
}

#[test]
fn a_command_block_reads_its_command_and_its_buttons() {
    let Some(s) = Stage::new() else { return };
    let (gui, mut cmd) = (&s.gui, crate::commands::CommandUi::default());
    let mut op = crate::op_screens::OpScreen::command_block("say hi");
    let mut ears = Ears::new();
    let heard = ears.hear(&gui.lang, OPENED, |out| op.narrate(gui, &mut cmd, None, out));
    let field = s.with("gui.narrate.editBox", &[&s.t("advMode.command"), "say hi"]);
    assert!(heard.contains(&field), "{heard}");
    assert!(op.edits_directly(), "its field takes what is typed");
    let mut found = Vec::new();
    for _ in 0..6 {
        op.key(Some(gui), KeyCode::Tab, NONE, None);
        found.push(ears.hear(&gui.lang, KEYBOARD, |out| op.narrate(gui, &mut cmd, None, out)));
    }
    let value = |v: &str| s.value("advMode.mode", v);
    let first = found.iter().find(|h| h.contains(&s.button(&value("advMode.mode.sequence"))));
    let first = first.unwrap_or_else(|| panic!("{found:#?}"));
    // What the button shows next, its value alone.
    assert!(first.contains(&s.with("narration.cycle_button.usage.focused", &[&s.t("advMode.mode.auto")])), "{first}");
}

#[test]
fn the_chat_says_how_to_use_it_then_what_is_typed() {
    let Some(s) = Stage::new() else { return };
    let hear = |typed: &str, restricted| {
        Ears::new().hear(&s.gui.lang, OPENED, |out| crate::narrator_app::narrate_chat(typed, restricted, out))
    };
    let (title, usage) = (s.t("chat_screen.title"), s.t("chat_screen.usage"));
    assert_eq!(hear("", None), [&*title, &usage].join(". "));
    let message = s.with("chat_screen.message", &["hello"]);
    assert_eq!(hear("hello", None), [&*title, &message, &usage].join(". "));
    use crate::chat::Restriction;
    for (any, friends_only, key) in [
        (true, false, "chat_screen.restricted.narration"),
        (true, true, "chat_screen.restricted.narration"),
        (false, true, "chat_screen.restricted_friends_only.narration"),
    ] {
        assert_eq!(hear("", Restriction::of(any, friends_only)), [&*title, &usage, &s.t(key)].join(". "));
    }
    assert_eq!(Restriction::of(false, false), None);
}

#[test]
fn a_suggestion_is_said_when_it_is_chosen() {
    use crate::commands::{CommandUi, Key};
    let Some(s) = Stage::new() else { return };
    let mut chat = crate::chat::Chat::default();
    let mut cmd = CommandUi::default();
    cmd.allowed = (true, true);
    cmd.set_completions(0, vec!["alpha".into(), "alpine".into()]);
    chat.open("");
    cmd.open(&mut chat);
    let said = |cmd: &mut CommandUi| cmd.chosen.take().map(|c| rc_text::plain_string(&c, &s.gui.lang));
    let text = |i: &str, name: &str| Some(s.with("narration.suggestion", &[i, "2", name]));
    chat.input.as_mut().expect("input").set(vec!['a', 'l'], 2);
    cmd.text_changed(&mut chat);
    assert_eq!(said(&mut cmd), None, "nothing asked for yet");
    cmd.key(&mut chat, Key::Tab { shift: false });
    assert_eq!(said(&mut cmd), text("1", "alpha"));
    cmd.key(&mut chat, Key::Down);
    assert_eq!(said(&mut cmd), text("2", "alpine"));
    assert_eq!(said(&mut cmd), None);
}

/// Every screen of a container says its title; some of them have components.
#[test]
fn containers_read_their_title_and_their_components() {
    use crate::inventory::PlayerInventory;
    use crate::menu::Kind;
    use crate::menu_special::Sp;
    use crate::screens_work::drawing_tests as work;
    use crate::tooltips::test_fixture::{TooltipWorld, world_inputs_lock};
    let Some(s) = Stage::new() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let book = crate::recipe_book::RecipeBook::new();
    let rules = crate::screens::ItemRules {
        infos: &world.data.items,
        names: &world.item_names,
        ids: &world.ids,
        data: &world.data,
    };
    let hear_at = |sp: Sp, step: Option<work::Step>, at: (i32, i32), focus| {
        let mut inventory = PlayerInventory::default();
        inventory.open(1, Kind::Special(sp), Some(Component::text("Title")));
        if let Some(step) = step {
            step(&world, inventory.container.as_mut().expect("menu"));
        }
        let (w, h) = crate::menu_special::image_size(sp);
        let corner = ((s.gui.width as i32 - w) / 2, (s.gui.height as i32 - h) / 2);
        let mouse = Some(((corner.0 + at.0) as f32, (corner.1 + at.1) as f32));
        let mut ears = Ears::new();
        ears.hear(&s.gui.lang, OPENED, |out| {
            let (name_of, tooltip_of) = (&|_: &_| String::new(), &|_: &_| String::new());
            let around = crate::slot_narration::Around { focus, mouse, name_of, tooltip_of, enchantments: &[], spectator: false };
            crate::screens::narration::narrate(&s.gui, &inventory, &book, &rules, &around, out);
        })
    };
    let hear = |sp: Sp, step, at| hear_at(sp, step, at, None);
    assert_eq!(hear(Sp::Loom, None, (0, 0)), s.opened("Title"));
    // The name has the focus only once it is clicked.
    assert_eq!(hear(Sp::Anvil, Some(work::naming(true)), (0, 0)), s.opened("Title"));
    let field = s.with("gui.narrate.editBox", &[&s.t("container.repair"), "Sting"]);
    let name = hear(Sp::Anvil, Some(work::naming(true)), (70, 28));
    assert!(name.starts_with(&format!("Title. {field}")), "{name}");
    // The offers are one element, like each group of slots (costs, result, inventory, hotbar).
    let offer = hear(Sp::Merchant, Some(work::merchant(1, true)), (10, 25));
    let words = |s: &Stage, n: &str| s.with("narration.count_and_item", &[n, ""]);
    let title = s.with("narration.trade_offer.one_cost", &[&words(&s, "20"), &words(&s, "6")]);
    let list = |n: &str| s.with("narrator.position.list", &["1", n]);
    let usage = s.t("narration.button.usage.hovered");
    assert_eq!(offer, format!("Title. {title}. {}. {}. {usage}", s.rank(1, 5), list("2")));
    let focus = Some(crate::slot_focus::Target::Button(0));
    let focused = hear_at(Sp::Merchant, Some(work::merchant(1, true)), (0, 0), focus);
    let arrows = s.t("narration.group_navigation.usage.direction.vertical");
    assert!(focused.contains(&s.with("narration.group_navigation.usage.trade", &[&arrows])), "{focused}");
    // The recipe chosen; the patterns; the enchantment nobody can read here, and its cost.
    let recipe = hear(Sp::Stonecutter, Some(work::stonecutter(6, false)), (55, 20));
    let name = s.with("narration.recipe", &[&s.with("gui.narrate.button", &[""])]);
    assert!(recipe.starts_with(&format!("Title. {}. ", s.with("narrator.select", &[&name]))), "{recipe}");
    let cell = s.with("narrator.position.grid", &["1", "4", "1", "2"]);
    assert!(recipe.contains(&cell), "{recipe}");
    let empty = hear(Sp::Loom, None, (14, 27));
    assert!(empty.contains(&s.rank(1, 5)), "the list without patterns still counts: {empty}");
    // An effect of the beacon is not called a button.
    let effect = hear(Sp::Beacon, Some(work::beacon(4, None)), (60, 30));
    let name = s.t("effect.minecraft.speed");
    assert!(effect.starts_with(&format!("Title. {name}. ")), "{effect}");
}

#[test]
fn a_link_is_read_before_it_opens() {
    let Some(s) = Stage::new() else { return };
    let mut confirm = crate::links::tests::link_confirmation("https://example.com");
    let heard = Ears::new().hear(&s.gui.lang, OPENED, |out| confirm.narrate(&s.gui, out));
    let question =
        format!("{}. https://example.com. {}. ", s.t("chat.link.confirm"), s.t("chat.link.warning"));
    assert!(heard.starts_with(&question), "{heard}");
    // The same question out of a world, whose warning is optional.
    let text = Component::text;
    let plain = crate::server_list::Column::question(text("Title"), text("Text"), Vec::new());
    let hear = |c: &crate::server_list::Column| Ears::new().hear(&s.gui.lang, OPENED, |out| c.narrate(out));
    assert_eq!(hear(&plain), s.opened("Title. Text"));
    assert_eq!(hear(&plain.with_warning(text("Beware"))), s.opened("Title. Text. Beware"));
}

/// Other players: the title with the server, then a row by its player and what its button does.
#[test]
fn a_player_is_said_with_its_state() {
    let Some(s) = Stage::new() else { return };
    let (mut ears, mut o) = (Ears::new(), options(1));
    let mut menus = Menus::new(Vec::new());
    menus.world.server_name = "Home".into();
    menus.world.set_players(vec![crate::world_options::Player { uuid: 7, name: "Amy".into() }]);
    menus.open(Id::Social, false);
    let title = s.with("gui.player_interactions.title.full", &["Home"]);
    let heard = ears.hear(&s.gui.lang, OPENED, |out| menus.narrate(&s.gui, &o, false, out));
    assert!(heard.starts_with(&title), "{heard}");
    // Tab shown, order, search, then the row.
    let mut heard = String::new();
    for _ in 0..4 {
        menus.key(&s.gui, &mut o, KeyCode::Tab, NONE);
        heard = ears.hear(&s.gui.lang, KEYBOARD, |out| menus.narrate(&s.gui, &o, false, out));
    }
    let button = s.with("gui.friends.narration.button.player_options", &["Amy"]);
    let row = format!("Amy. {}. {}", s.t("gui.friends.presence.status.online"), s.button(&button));
    assert!(heard.contains(&row), "{row}\n{heard}");
}

#[test]
fn the_statistics_read_their_rows() {
    let Some(s) = Stage::new() else { return };
    let stats = crate::stats::Stats::default();
    let mut screen = crate::stats_screen::StatsScreen::new(&stats, false, false);
    let hear = |screen: &mut crate::stats_screen::StatsScreen, mouse| {
        Ears::new().hear(&s.gui.lang, OPENED, |out| screen.narrate(&s.gui, &stats, &|_| String::new(), mouse, out))
    };
    // Still waiting for the server: the tab under the mouse says so.
    let heard = hear(&mut screen, Some((s.gui.width / 2.0, 12.0)));
    let tab = s.with("gui.narrate.tab", &[&s.t("stat.itemsButton")]);
    assert!(heard.starts_with(&format!("{}. {tab}. ", s.t("gui.stats"))), "{heard}");
    assert!(heard.contains(&s.t("multiplayer.downloadingStats")), "{heard}");
}

#[test]
fn the_search_of_the_debug_options_reads_the_list_again() {
    let Some(s) = Stage::new() else { return };
    let mut debug = crate::debug_screen::DebugScreen::new(None);
    assert!(!debug.options_filtered(), "closed");
    debug.options_screen = Some(crate::debug_options::OptionsScreen::default());
    let heard = Ears::new().hear(&s.gui.lang, OPENED, |out| debug.narrate_options(&s.gui, 0, out));
    let field = s.with("gui.narrate.editBox", &[&s.t("debug.options.search"), ""]);
    assert!(heard.starts_with(&format!("{}. {field}", s.t("debug.options.title"))), "{heard}");
    assert!(!debug.options_filtered());
    let mut events = Vec::new();
    debug.options_screen.as_mut().expect("open").panel.typed("fps", &mut events);
    assert!(debug.options_filtered());
    assert!(!debug.options_filtered(), "asked once");
    // With reduced information, the name of a forbidden option is said with its code of style.
    for (reduced, name) in [(false, "chunk_render_stats"), (true, "chunk_render_stats"), (false, "biome"), (true, "\u{a7}obiome")] {
        debug.joined(8, reduced);
        debug.options_screen = Some(crate::debug_options::OptionsScreen::default());
        let mut ears = Ears::new();
        ears.hear(&s.gui.lang, OPENED, |out| debug.narrate_options(&s.gui, 0, out));
        let heard: Vec<String> = (0..12)
            .map(|_| {
                let panel = &mut debug.options_screen.as_mut().expect("open").panel;
                panel.key(KeyCode::Tab, NONE, &mut Vec::new());
                ears.hear(&s.gui.lang, KEYBOARD, |out| debug.narrate_options(&s.gui, 0, out))
            })
            .collect();
        let now = ["never", "inOverlay", "alwaysOn"].map(|v| s.with(&format!("debug.entry.currently.{v}"), &[name]));
        assert!(heard.iter().any(|h| now.iter().any(|n| h.contains(n))), "{now:?}\n{heard:#?}");
    }
}

/// What the chat gives to say since the last time.
fn told(chat: &mut crate::chat::Chat) -> Vec<(Option<Source>, String)> {
    let text = |(source, c): (Option<Source>, Component)| (source, rc_text::plain_string(&c, &Lang::default()));
    std::mem::take(&mut chat.told).into_iter().map(text).collect()
}

#[test]
fn a_message_is_said_when_it_is_shown() {
    use rc_client::ChatTag;
    let mut chat = crate::chat::Chat::default();
    let text = Component::text;
    let say = |chat: &mut crate::chat::Chat, tag| {
        chat.add(text("<Ann> hello"), tag);
        chat.attach_narration(text("Ann says hello"));
    };
    chat.add(text("Welcome"), ChatTag::System);
    say(&mut chat, ChatTag::Secure);
    say(&mut chat, ChatTag::Error);
    let ann = |source| (Some(source), "Ann says hello".to_owned());
    let expected = [(Some(Source::SystemChat), "Welcome".to_owned()), ann(Source::Chat), ann(Source::SystemChat)];
    assert_eq!(told(&mut chat), expected);
    // The integrated server writes in the chat what the game says itself.
    chat.add(Component::translate("menu.multiplayerOptions.publish.stopped", Vec::new()), ChatTag::System);
    assert_eq!(told(&mut chat)[0].0, Some(Source::System));
    // Delayed: when its turn comes.
    chat.settings.delay = 60.0;
    say(&mut chat, ChatTag::Secure);
    assert_eq!(told(&mut chat), []);
    chat.accept_next();
    assert_eq!(told(&mut chat), [ann(Source::Chat)]);
    // Hidden: nothing.
    chat.settings.delay = 0.0;
    chat.settings.only_secure = true;
    say(&mut chat, ChatTag::NotSecure);
    chat.settings.visibility = 1;
    say(&mut chat, ChatTag::Secure);
    assert_eq!(told(&mut chat), []);
    chat.add(text("Welcome"), ChatTag::System);
    assert_eq!(told(&mut chat).len(), 1);
    chat.settings.visibility = 2;
    chat.add(text("Welcome"), ChatTag::System);
    assert_eq!(told(&mut chat), []);
    // Those of the client's own local network are shown and said whatever the visibility.
    let before = chat.visible_messages();
    for key in ["menu.multiplayerOptions.publish.stopped", "commands.publish.failed"] {
        chat.add(Component::translate(key, Vec::new()), ChatTag::System);
        assert_eq!(told(&mut chat)[0].0, Some(Source::System));
    }
    assert_eq!(chat.visible_messages(), before + 2);
}

/// Ctrl+B in the creative inventory: the search has the focus from the opening of its tab on, until
/// another tab, or the keyboard, takes it.
#[test]
fn the_search_of_the_creative_screen_holds_the_shortcut() {
    use rc_data::CreativeKind::{Category, Search};
    let mut data = rc_data::VersionData::default();
    for kind in [Search, Category] {
        data.creative.tabs.push(rc_data::CreativeTab { kind, ..Default::default() });
    }
    let mut c = crate::creative_screen::CreativeScreen::default();
    let click = |c: &mut crate::creative_screen::CreativeScreen, x: f32| c.search_press((0, 0), (x, 10.0), false, false);
    assert_eq!(c.kind(&data), Search);
    assert!(!click(&mut c, 10.0) && !c.typing(&data), "beside the field");
    assert!(click(&mut c, 100.0) && c.typing(&data));
    // Another tab hides it; the tab just chosen has the focus.
    c.search.set_value("stone");
    c.select(&data, 1, &[]);
    assert!(!c.typing(&data));
    c.select(&data, 0, &[]);
    assert!(!c.typing(&data) && c.search.text.is_empty());
    // Laid out again, or opened again: the focus of a new screen.
    c.laid_out_again(&data, &[]);
    assert!(c.typing(&data));
    c.editing = false;
    let params = crate::creative::Params { features: Vec::new(), permission: false, generation: 0 };
    c.open_remembered_tab(&data, &Default::default(), params, &[]);
    c.tab = 0;
    assert!(c.typing(&data), "opened again");
}

/// Other players, a search nobody matches: the action of a tab clicked comes before the focus leaves
/// the field, so "nobody found" is only said when another component had it. The tab shown does nothing.
#[test]
fn a_tab_clicked_while_searching_does_not_say_that_nobody_was_found() {
    let Some(s) = Stage::new() else { return };
    // Identifier of this test only: the muted players are shared by the whole process.
    let uuid = 0x4d34_3100_0000_4000_8000_0000_0000_0001;
    rc_client::chat::set_hidden(uuid, true);
    let mut o = options(1);
    const FIELD: (f32, f32) = (150.0, 62.0);
    const ALL: (f32, f32) = (80.0, 29.0);
    const MUTED: (f32, f32) = (140.0, 29.0);
    const BLOCKED: (f32, f32) = (210.0, 29.0);
    let searching = |o: &mut Options| {
        let mut menus = Menus::new(Vec::new());
        menus.world.set_players(vec![crate::world_options::Player { uuid, name: "Amy".into() }]);
        menus.open(Id::Social, false);
        menus.press(&s.gui, o, FIELD, 0, false);
        menus.typed(&s.gui, o, "zzz");
        menus
    };
    let said = |actions: Vec<crate::menus::Action>| -> Vec<String> {
        let text = |a| if let crate::menus::Action::Say(t) = a { Some(t) } else { None };
        actions.into_iter().filter_map(text).collect()
    };
    let nobody = s.t("gui.player_interactions.search.no_results");
    let click = |menus: &mut Menus, o: &mut Options, m| said(menus.press(&s.gui, o, m, 0, false));
    let mut menus = searching(&mut o);
    assert_eq!(click(&mut menus, &mut o, MUTED), [""; 0], "someone is muted");
    assert_eq!(click(&mut menus, &mut o, MUTED), [""; 0], "tab already shown");
    assert_eq!(click(&mut menus, &mut o, ALL), [nobody.as_str()], "a tab had the focus");
    let mut menus = searching(&mut o);
    let link = s.t("gui.player_interactions.empty_blocked.link");
    assert_eq!(click(&mut menus, &mut o, BLOCKED), [s.with("gui.player_interactions.empty_blocked", &[&link])]);
    // By the keyboard: from the field back to the order button, then to the tab shown, whose neighbour
    // is shown by the arrow that reaches it.
    let mut menus = searching(&mut o);
    let mut key = |k, mods| said(menus.key(&s.gui, &mut o, k, mods));
    assert_eq!(key(KeyCode::Tab, ModifiersState::SHIFT), [""; 0]);
    assert_eq!(key(KeyCode::Enter, NONE), [nobody.as_str()], "other order");
    assert_eq!(key(KeyCode::Tab, ModifiersState::SHIFT), [""; 0]);
    assert_eq!(key(KeyCode::ArrowRight, NONE), [nobody.as_str()]);
    rc_client::chat::set_hidden(uuid, false);
}

/// Other players, the only ones muted have left: the page is empty and shows "nobody muted", but
/// someone is, so nothing is said, on the tab nor at each letter of the search.
#[test]
fn a_muted_player_who_left_keeps_the_empty_page_quiet() {
    let Some(s) = Stage::new() else { return };
    // Identifiers of this test only: the muted players are shared by the whole process.
    let gone = 0x4d34_3100_0000_4000_8000_0000_0000_0002;
    rc_client::chat::set_hidden(gone, true);
    let mut o = options(1);
    let mut menus = Menus::new(Vec::new());
    menus.world.set_players(vec![crate::world_options::Player { uuid: gone + 1, name: "Amy".into() }]);
    menus.open(Id::Social, false);
    let count = |actions: Vec<crate::menus::Action>| {
        actions.iter().filter(|a| matches!(a, crate::menus::Action::Say(_))).count()
    };
    let tab = count(menus.press(&s.gui, &mut o, (140.0, 29.0), 0, false));
    // The order, the field, then a letter: the two other tabs are not on the way.
    for _ in 0..2 {
        menus.key(&s.gui, &mut o, KeyCode::Tab, NONE);
    }
    let letter = count(menus.typed(&s.gui, &mut o, "z"));
    assert_eq!([tab, letter], [0, 0]);
    // The letter went to the field: from the order before it, nobody is found.
    menus.key(&s.gui, &mut o, KeyCode::Tab, ModifiersState::SHIFT);
    assert_eq!(count(menus.key(&s.gui, &mut o, KeyCode::Enter, NONE)), 1);
    rc_client::chat::set_hidden(gone, false);
}

#[test]
fn messages_of_the_client_are_said() {
    let mut chat = crate::chat::Chat::default();
    let said = |chat: &mut crate::chat::Chat| told(chat).into_iter().map(|t| t.0).collect::<Vec<_>>();
    let text = || Component::text("x");
    chat.add_client(text());
    chat.add_client_told(text(), Some(Source::SystemChat));
    chat.add_client_told(text(), None);
    assert_eq!(said(&mut chat), [Some(Source::System), Some(Source::SystemChat), None]);
    chat.settings.visibility = 2;
    chat.add_client(text());
    chat.add_client_told(text(), Some(Source::SystemChat));
    assert_eq!(said(&mut chat), [Some(Source::System)]);
    // Above the hotbar: a text of the client cuts what is being said, that of a title is not said.
    chat.action_bar(text());
    chat.now_playing(text());
    chat.server_action_bar(text(), true);
    chat.server_action_bar(text(), false);
    assert_eq!(said(&mut chat), [None, None, Some(Source::System)]);
}

#[test]
fn the_player_list_is_said_in_its_order() {
    use crate::tablist::told;
    let mut players = crate::players::PlayerList::default();
    let lang = Lang::load(br#"{"multiplayer.player.list.narration": "Online: %s"}"#, None, None);
    let said = |players: &_| rc_text::plain_string(&told(players, &Default::default()), &lang);
    assert_eq!(said(&players), "Online: ");
    for (uuid, name, listed) in [(3, "carl", true), (1, "Ann", true), (2, "bob", true), (4, "Dan", false)] {
        players.map.insert(uuid, crate::players::PlayerEntry { name: name.into(), listed, ..Default::default() });
    }
    assert_eq!(said(&players), "Online: Ann, bob, carl");
}

/// With the interface hidden (F1) the list is neither shown nor said; still held when the interface
/// comes back, it is said then, once.
#[test]
fn a_hidden_interface_keeps_the_player_list_silent() {
    let mut list = crate::tablist::TabList::default();
    let mut step = |hidden: bool, held: bool| list.appears(hidden, held);
    assert!(!step(true, false) && !step(true, true) && !step(true, true), "F1, then the key");
    assert!(step(false, true), "interface back, key still held");
    assert!(!step(false, true), "said once");
    // Hidden then shown again with the key held all along: the list never closed.
    assert!(!step(true, true) && !step(false, true));
    // Released and pressed again while hidden: nothing moved either.
    assert!(!step(true, false) && !step(true, true) && !step(false, true));
    assert!(!step(false, false) && step(false, true), "ordinary press");
}

/// Titles of the columns of the flat world layers.
#[test]
fn the_titles_of_a_list_are_its_first_row() {
    use crate::widgets::{Entry, List};
    let mut l = List::new(0, 10, 300, 60, 220, 24);
    l.entries = (0..2).map(|i| Entry { top: 13 + i * 24, h: 24, label: Vec::new() }).collect();
    l.content = 200;
    let over = |l: &List, x: f32, y: f32| l.over_titles((x, y), 13);
    assert_eq!([11.0, 13.0, 24.5, 25.0].map(|y| over(&l, 150.0, y)), [false, true, true, false]);
    assert!(!over(&l, 20.0, 13.0), "beside the rows");
    l.set_scroll(10.0);
    // Scrolled: what is left of them in the list.
    assert_eq!([9.0, 12.0, 15.5].map(|y| over(&l, 150.0, y)), [false, true, false]);

    let mut p = Panel::new(vec![Widget::button(1, 0, 80, 100, "Remove")]);
    p.list = Some(l);
    let lang = words();
    let mut heard = |on_titles: bool| {
        let rows = ["Material. Height", "entry(Grass)", "entry(Dirt)"].map(String::from).to_vec();
        Ears::new().hear(&lang, OPENED, |out| p.narrate_rows(out, 1, rows, on_titles))
    };
    let said = heard(true);
    assert!(said.contains("row 1/3") && said.contains("Material. Height"), "{said}");
    assert!(!heard(false).contains("row"));
}
