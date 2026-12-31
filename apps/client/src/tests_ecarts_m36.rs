//! Keys, options and menus: pause without its menu, keys that acted on nothing, option values on the
//! grid of the game, screens of the options, window at launch, demo mode. Each test fails without the
//! correction it is about.

use super::*;
use crate::keys::{self, Input, Opens};

const NO_MOD: ModifiersState = ModifiersState::empty();
const MIDDLE: u8 = 2;

/// Menus open on `ids`, in the world.
fn menus(ids: &[Id]) -> Menus {
    let mut m = Menus::default();
    for &id in ids {
        m.open(id, false);
    }
    m
}

fn text(msg: &[StyledChar]) -> String {
    msg.iter().map(|s| s.c).collect()
}

/// Interface of the installed game at scale 2; `None` (test skipped) without a game or a GPU.
fn interface() -> Option<(crate::gui::tests_opt::Env, Gui)> {
    let e = crate::gui::tests_opt::env()?;
    let mut gui = crate::gui::tests_opt::gui(&e, crate::gui::tests_opt::ALL);
    gui.begin(1280, 720);
    Some((e, gui))
}

// ---------- Pause ----------

/// F3 held with Escape pauses without the menu, only where the game can pause.
#[test]
fn debug_modifier_pauses_without_the_menu() {
    assert_eq!(pause_screen(true, true, false), Id::Paused);
    assert_eq!(pause_screen(false, true, false), Id::Pause, "Escape alone");
    assert_eq!(pause_screen(true, false, false), Id::Pause, "on a server");
    assert_eq!(pause_screen(true, true, true), Id::Pause, "world open to the LAN");
    assert_eq!(Id::Paused.title(), "menu.paused");
}

/// Escape used with F3 does not leave the debug overlay toggling when F3 is released.
#[test]
fn escape_counts_as_use_of_the_debug_modifier() {
    for (held, same_key, used) in [(true, true, true), (true, false, false), (false, true, false)] {
        let mut d = crate::debug_screen::DebugScreen::new(None);
        d.modifier_down = held;
        d.escape_in_game(same_key);
        assert_eq!(d.modifier_used, used, "held {held}, overlay on the modifier {same_key}");
    }
}

/// The bare pause has no component; Escape gives the game back, once. Outside the world no resume.
#[test]
fn leaving_the_last_screen_resumes_the_game() {
    let mut o = Options::default();
    let resumes = |out: &[Action]| out.iter().filter(|a| matches!(a, Action::Resume)).count();
    for id in [Id::Paused, Id::Pause, Id::Social, Id::Confirm(Confirm::DemoIntro)] {
        let (mut m, mut out) = (menus(&[id]), Vec::new());
        m.pop(&mut o, &mut out);
        assert_eq!((m.is_open(), resumes(&out)), (false, 1), "{id:?}");
    }
    let (mut m, mut out) = (menus(&[Id::Pause, Id::Options]), Vec::new());
    m.pop(&mut o, &mut out);
    assert_eq!((m.top(), resumes(&out)), (Some(Id::Pause), 0));
    let (mut m, mut out) = (menus(&[Id::Options]), Vec::new());
    m.outside = true;
    m.pop(&mut o, &mut out);
    assert_eq!(resumes(&out), 0, "title screen below");
}

// ---------- Keys ----------

/// What a press of `inp` opens in the game: input, assignments, effect of each action.
fn opened(binds: &keys::Binds, inp: Input) -> Vec<Opens> {
    binds.matching(inp).filter_map(keys::opens).collect()
}

/// The keys of the advancements, of the social interactions and of the menu of the spectator open them,
/// by default and once bound to another key or to a mouse button.
#[test]
fn keys_open_what_they_are_bound_to() {
    let mut o = Options::default();
    let mut binds = keys::Binds::default();
    binds.sync(&o);
    let key = Input::Key;
    assert_eq!(opened(&binds, key(KeyCode::KeyL)), [Opens::Advancements]);
    assert_eq!(opened(&binds, key(KeyCode::KeyP)), [Opens::Social]);
    assert_eq!(opened(&binds, Input::Mouse(MIDDLE)), [Opens::SpectatorMenu]);
    assert!(binds.matching(Input::Mouse(MIDDLE)).any(|i| i == keys::PICK), "and still picks a block");
    o.set("key_key.advancements", Val::S("key.mouse.4".into()));
    o.set("key_key.otherPlayers", Val::S("key.mouse.5".into()));
    o.set("key_key.spectatorHotbar", Val::S("key.keyboard.m".into()));
    binds.sync(&o);
    assert_eq!(opened(&binds, Input::Mouse(3)), [Opens::Advancements], "side button");
    assert_eq!(opened(&binds, Input::Mouse(4)), [Opens::Social]);
    assert_eq!(opened(&binds, key(KeyCode::KeyM)), [Opens::SpectatorMenu]);
    for left in [key(KeyCode::KeyL), key(KeyCode::KeyP), Input::Mouse(MIDDLE)] {
        assert_eq!(opened(&binds, left), [], "{left:?} no longer bound to it");
    }
}

/// F3 + L records the performance and stops there: the advancements, on the same key, do not open. A
/// combination that cannot act, or bound elsewhere, leaves the key to the game.
#[test]
fn debug_combination_keeps_the_key_from_the_game() {
    use crate::debug_keys::combination;
    let mut o = Options::default();
    let mut binds = keys::Binds::default();
    binds.sync(&o);
    let (l, b) = ("key.keyboard.l", "key.keyboard.b");
    assert_eq!(opened(&binds, Input::Key(KeyCode::KeyL)), [Opens::Advancements], "the same key");
    assert!(combination(&o, l, false, false), "whatever the state of the game");
    assert!(combination(&o, b, true, false) && !combination(&o, b, false, false), "hit boxes need a player");
    let n = o.s("key_key.debug.switchGameMode").to_owned();
    assert!(combination(&o, &n, true, true) && !combination(&o, &n, true, false), "{n}: selector");
    o.set("key_key.debug.profiling", Val::S("key.keyboard.j".into()));
    assert!(!combination(&o, l, true, true), "bound elsewhere");
    // A key the game has no name for is not the key of the unbound combinations.
    o.set("key_key.debug.clearChat", Val::S("key.keyboard.unknown".into()));
    assert!(!combination(&o, "key.keyboard.unknown", true, true), "unbound");
}

/// Order of a key event: the F3 combinations, then the open screens, then the actions of the game,
/// which alone open the advancements by their key.
#[test]
fn debug_keys_come_before_the_screens_and_the_game() {
    let at = |call: &str| {
        let source = include_str!("app_window.rs");
        assert_eq!(source.matches(call).count(), 1, "{call}");
        source.find(call)
    };
    let debug = at("self.debug_key_event(");
    assert!(debug < at("self.progress_window_event("));
    assert!(at("self.progress_window_event(") < at("self.game_keyboard("));
    let progress = include_str!("progress_app.rs");
    let input = progress.split("fn progress_window_event").nth(1).expect("input of the screen");
    assert!(!input.contains("open_advancements"), "opened by the assignments only");
}

/// The key of the social interactions opens them on a server and in a world open to the LAN; alone in
/// singleplayer, only the message.
#[test]
fn social_key_opens_only_in_multiplayer() {
    assert!(social_opens(false, false), "server");
    assert!(social_opens(true, true), "open to the LAN");
    assert!(!social_opens(true, false));
}

/// The outlines ask for both the spectator mode and the key held.
#[test]
fn outlines_need_the_spectator_and_the_key() {
    let mut binds = keys::Binds::default();
    assert!(!binds.outlines_players(3), "key up");
    binds.force(keys::SPECTATOR_OUTLINES, true);
    assert!(binds.outlines_players(3));
    assert!(!binds.outlines_players(0) && !binds.outlines_players(1), "not a spectator");
}

/// Presses of the spectator's menu key wait for the spectator mode, one by one, and a screen drops
/// them.
#[test]
fn spectator_menu_presses_wait_for_the_mode() {
    let mut act = crate::interact::Interact::default();
    act.spectator_press();
    act.spectator_press();
    assert!(!act.take_spectator_press(0), "survival: kept");
    assert!(act.take_spectator_press(3));
    assert!(act.take_spectator_press(3));
    assert!(!act.take_spectator_press(3), "all used");
    act.spectator_press();
    act.forget_presses();
    assert!(!act.take_spectator_press(3), "forgotten with the screen");
}

/// Outlines of the players shown to a spectator who holds the key: every player, in the colour of its
/// team or white; nothing else.
#[test]
fn spectator_sees_every_player_outlined() {
    use rc_client::EntityEvent;
    use rc_packets::entity::AddEntity;
    let data = rc_testdata::version_data().expect("version data missing (extraction)");
    let names = data.registry("minecraft:entity_type").expect("type registry").entries.clone();
    let mut ents = crate::entities::Entities {
        type_names: names,
        dims: data.entity_dims.clone(),
        local: -7,
        ..Default::default()
    };
    let mut players = crate::players::PlayerList::default();
    for (id, kind) in [(1, "player"), (2, "player"), (3, "mannequin"), (4, "cow")] {
        let at = ents.type_names.iter().position(|n| n.strip_prefix("minecraft:") == Some(kind)).expect(kind);
        ents.apply(EntityEvent::Add(Box::new(AddEntity {
            id,
            uuid: id as u128,
            kind: at as i32,
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        })));
        let entry = crate::players::PlayerEntry { name: format!("p{id}"), ..Default::default() };
        players.map.insert(id as u128, entry);
    }
    let mut scores = crate::scoreboard::Scoreboard::default();
    let params = rc_packets::scores::TeamParams {
        display: None,
        prefix: None,
        suffix: None,
        nametag: 0,
        collision: 0,
        color: Some(12),
        options: 0,
    };
    scores.apply(rc_packets::scores::ScoreEvent::Team {
        name: "red".into(),
        mode: 0,
        params: Some(params),
        members: vec!["p2".into()],
    });
    let mut out = hashbrown::HashMap::new();
    crate::app_entity_sets::add_player_outlines(&mut out, &ents, &players, &scores);
    let red = scores.team_rgb("p2").expect("coloured team");
    assert_eq!((out.len(), out.get(&1), out.get(&2)), (2, Some(&0xff_ffff), Some(&red)));
}

/// The mouse turns the head in single precision, from a sensitivity worked out like the game's.
#[test]
fn mouse_turn_is_worked_out_in_single_precision() {
    let mut o = Options::default();
    o.set("mouseSensitivity", Val::F(0.5));
    let base = 0.5 * f64::from(0.6f32) + f64::from(0.2f32);
    assert_eq!(o.mouse_factor().to_bits(), (base * base * base * 8.0).to_bits());
    assert_ne!(o.mouse_factor().to_bits(), 1.0f64.to_bits(), "0.6 and 0.2 are not exact");
    for offset in [1.0f64, 7.3, -12.125, 1e-3] {
        assert_eq!(keys::turn_step(offset).to_bits(), (offset as f32 * 0.15f32).to_bits());
    }
}

// ---------- Option values ----------

/// A value written between two steps in `options.txt` is brought back to the step below, as the game
/// does on reading and on setting; the steps themselves stay.
#[test]
fn stepped_values_follow_the_game_grid() {
    let read = |key: &str, value: &str| Options::parse(&format!("{key}:{value}"));
    assert_eq!(read("entityDistanceScaling", "0.55").f("entityDistanceScaling"), 0.5);
    assert_eq!(read("maxFps", "125").i("maxFps"), 120);
    assert_eq!(read("chatDelay", "0.37").f("chatDelay"), 0.3);
    assert_eq!(read("chunkSectionFadeInTime", "0.76").f("chunkSectionFadeInTime"), 0.75);
    assert_eq!(read("notificationDisplayTime", "2.37").f("notificationDisplayTime"), 2.3);
    let wheel = read("mouseWheelSensitivity", "1.05").f("mouseWheelSensitivity");
    assert!((wheel - 10f64.powf(0.02)).abs() < 1e-12, "a power of ten by hundredths, the one below: {wheel}");
    let mut o = Options::default();
    o.set("maxFps", Val::I(125));
    assert_eq!(o.i("maxFps"), 120);
    for (key, per_unit, steps) in [("entityDistanceScaling", 4.0, 2..=20), ("chatDelay", 10.0, 0..=60)] {
        for n in steps {
            let v = f64::from(n) / per_unit;
            o.set(key, Val::F(v));
            assert_eq!(o.f(key), v, "{key}");
        }
    }
}

/// The wheel setting shows the value of its handle; the preset's handle stands on its quarter.
#[test]
fn sliders_show_the_step_they_stand_on() {
    let mut o = Options::default();
    for n in [-200, 0, 30, 100] {
        let v = 10f64.powf(f64::from(n) / 100.0);
        o.set("mouseWheelSensitivity", Val::F(v));
        let Val::F(shown) = pos_value("mouseWheelSensitivity", slider_pos("mouseWheelSensitivity", &o)) else {
            panic!("not a real");
        };
        assert!((shown - v).abs() < 1e-9 * v.max(1.0), "step {n}: {shown} for {v}");
    }
    for (preset, pos) in [("fast", 0.0), ("fancy", 1.0 / 3.0), ("fabulous", 2.0 / 3.0), ("custom", 1.0)] {
        o.set("graphicsPreset", Val::S(preset.into()));
        assert_eq!(slider_pos("graphicsPreset", &o), pos, "{preset}");
    }
}

/// Every step of the wheel, and what lies between two, reads like the game. The C library of Windows
/// gives its logarithms to the last bit (checked on the 301 steps with its Java runtime).
#[test]
fn wheel_steps_read_like_the_game() {
    let read = |hundredths: f64| crate::options::wheel_step(10f64.powf(hundredths / 100.0));
    for n in -200..=100 {
        assert!([n, n - 1].contains(&read(f64::from(n))), "step {n}");
        assert_eq!(read(f64::from(n) + 0.5), n, "above step {n}");
        if cfg!(windows) {
            let v = 10f64.powf(f64::from(n) / 100.0);
            assert_eq!(read(f64::from(n)), (v.log10() * 100.0).floor() as i32, "step {n}");
        }
    }
    assert_eq!([read(-112.0), read(29.0), read(30.0), read(58.0)], [-113, 28, 30, 57]);
}

/// Directional audio: the sound engine restarts at each change, never at the first pass, and the
/// tooltip follows the state.
#[test]
fn directional_audio_restarts_the_sound_at_each_change() {
    let mut v = crate::video::VideoState::default();
    assert!(!v.directional_audio_toggled(true, true), "read at launch");
    assert!(!v.directional_audio_toggled(true, false), "unchanged");
    assert!(v.directional_audio_toggled(false, false));
    assert!(!v.directional_audio_toggled(false, false));
    let mut o = Options::default();
    assert_eq!(directional_audio_tooltip(&o), "options.directionalAudio.off.tooltip");
    o.set(DIRECTIONAL_AUDIO, Val::B(true));
    assert_eq!(directional_audio_tooltip(&o), "options.directionalAudio.on.tooltip");
}

/// Sound option changed with its button, from the press to the tick of the menus: the engine is redone
/// and a single click is heard, with the mouse and with the keyboard.
#[test]
fn sound_rebuilt_from_its_button_clicks_once() {
    use crate::audio_slot::{Audio, apply_sound, build, play_clicks, tests as audio, volumes};
    let Some((_e, gui)) = interface() else { return };
    let assets = audio::assets("one-click");
    for (key, input) in [
        (DIRECTIONAL_AUDIO, "mouse"),
        (DIRECTIONAL_AUDIO, "keyboard"),
        ("soundDevice", "mouse"),
        ("showSubtitles", "mouse"),
    ] {
        let mut o = Options::default();
        let mut video = crate::video::VideoState::default();
        video.directional_audio_toggled(o.b(DIRECTIONAL_AUDIO), true);
        let mut sound = Audio::ready(build(assets.clone(), "", &volumes(&o), true, audio::headless));
        let mut m = menus(&[Id::Sounds]);
        m.layout(&gui, &o);
        let s = &mut m.stack[0];
        let at = s.opts.iter().position(|opt| match opt {
            Opt::Bool(k, _) => *k == key,
            Opt::Device => key == "soundDevice",
            _ => false,
        });
        let id = OPT_BASE + at.unwrap_or_else(|| panic!("{key} not on the screen")) as u32;
        s.panel.focus_widget(id);
        let (x, y, ..) = s.panel.get(id).map(|w| s.panel.rect(w)).expect("button");
        let at = ((x + 5) as f32, (y + 5) as f32);
        let out = match input {
            "mouse" => m.press(&gui, &mut o, at, 0, false),
            _ => m.key(&gui, &mut o, KeyCode::Enter, NO_MOD),
        };
        assert!(out.iter().any(|a| matches!(a, Action::Changed)), "{key}, {input}");
        if key == "soundDevice" {
            // The devices of the machine are not those of the test.
            o.set(key, Val::S("Headphones".into()));
        }
        let toggled = video.directional_audio_toggled(o.b(DIRECTIONAL_AUDIO), false);
        let device = o.s("soundDevice").to_owned();
        let v = volumes(&o);
        let rebuilt = apply_sound(&mut sound, &assets, &v, &device, (toggled, false), &mut m.clicks);
        assert_eq!(rebuilt, key != "showSubtitles", "{key}, {input}");
        play_clicks(&mut sound, &mut m.clicks);
        assert_eq!(sound.get().expect("engine").active(), 1, "{key}, {input}: clicks heard");
    }
}

// ---------- Window at launch ----------

/// Both sizes of `options.txt`, once given, win over the launcher's; one alone does nothing.
#[test]
fn window_size_of_the_options_wins() {
    let size = |w, h| crate::launch::launch_size((854, 480), (w, h));
    assert_eq!(size(1280, 720), (1280, 720));
    assert_eq!([size(1280, 0), size(0, 720), size(-1, -1), size(0, 0)], [(854, 480); 4]);
}

/// Fullscreen mode: the one of the options, otherwise the size given by the launcher.
#[test]
fn launcher_gives_the_fullscreen_size() {
    use crate::video::{VideoMode, wanted_mode};
    let of_launcher = wanted_mode("", Some((1280, 720))).expect("size of the launcher");
    assert_eq!((of_launcher.width, of_launcher.height), (1280, 720));
    assert!(wanted_mode("", None).is_none());
    let of_options = VideoMode { width: 1920, height: 1080, bits: [8; 3], refresh: 75.0 };
    assert_eq!(wanted_mode(&of_options.write(), Some((1280, 720))), Some(of_options));
    assert_eq!(wanted_mode("1280x720", Some((1280, 720))), Some(of_launcher), "unreadable setting");
    // It becomes the setting itself: "Current", chosen later, is no longer the launcher's mode.
    let launch =
        crate::launch::Launch { fullscreen_width: Some(1280), fullscreen_height: Some(720), ..Default::default() };
    let mut o = Options::default();
    crate::launch::set_window_size(&launch, &mut o);
    assert_eq!(o.s("fullscreenResolution"), of_launcher.write());
    crate::launch::set_window_size(&Default::default(), &mut o);
    assert_eq!(o.s("fullscreenResolution"), of_launcher.write());
}

/// "Current" fullscreen mode: the one of the screen's own rate, not the first of its size.
#[test]
fn current_mode_keeps_the_rate_of_the_screen() {
    use crate::video::{VideoMode, current_mode};
    let mode = |width, height, refresh| VideoMode { width, height, bits: [8; 3], refresh };
    let modes = [mode(1280, 720, 60.0), mode(1920, 1080, 144.0), mode(1920, 1080, 120.0), mode(1920, 1080, 60.0)];
    let at = |rate| current_mode(&modes, (1920, 1080), rate);
    assert_eq!((at(Some(59_950)), at(Some(120_000)), at(Some(144_000))), (Some(3), Some(2), Some(1)));
    assert_eq!(at(None), Some(1), "rate unknown");
    assert_eq!(current_mode(&modes, (800, 600), Some(60_000)), None);
}

// ---------- Screens ----------

/// No friends list here: its button is there, inactive.
#[test]
fn friends_button_is_greyed() {
    assert!(!friends_available());
}

/// Statistics: header band, then the menu background, whatever the size.
#[test]
fn statistics_have_two_backgrounds() {
    let [head, body] = crate::stats_screen::background_rects(427, 240);
    assert_eq!((head.0, body.0), ("bg/tab_header_background", "bg/inworld_menu_background"));
    assert_eq!((head.2[1], head.2[3]), (0, body.2[1]), "one above the other");
    assert_eq!((body.2[2], body.2[3]), (427, 240));
}

/// Escape on the language screen leaves the language as it was; "Done" applies the one highlighted.
#[test]
fn escape_does_not_apply_the_language() {
    let Some((_e, gui)) = interface() else { return };
    let code = |c: &str| Language { code: c.into(), name: c.into(), region: String::new(), bidirectional: false };
    let applied = |out: &[Action]| out.iter().any(|a| matches!(a, Action::Language(c) if c == "fr_fr"));
    for confirm in [false, true] {
        let mut o = Options::default();
        let mut m = Menus { languages: vec![code("en_us"), code("fr_fr")], ..menus(&[Id::Options, Id::Language]) };
        m.layout(&gui, &o);
        let row = m.stack[1].shown.iter().position(|c| c == "fr_fr").expect("listed");
        m.stack[1].panel.list.as_mut().expect("list").selected = Some(row);
        let out = if confirm {
            m.handle(&gui, &mut o, vec![Event::Press(DONE)])
        } else {
            m.key(&gui, &mut o, KeyCode::Escape, NO_MOD)
        };
        assert_eq!(m.top(), Some(Id::Options));
        assert_eq!((applied(&out), o.s("lang") == "fr_fr"), (confirm, confirm));
    }
}

/// Key list: category titles take the focus and span the list, at the heights of the game.
#[test]
fn key_categories_take_the_focus() {
    let Some((_e, gui)) = interface() else { return };
    let mut o = Options::default();
    let mut m = menus(&[Id::Keybinds]);
    m.layout(&gui, &o);
    let s = &m.stack[0];
    let titles: Vec<&Widget> = s.panel.widgets.iter().filter(|w| w.in_list && matches!(w.kind, Kind::Title)).collect();
    assert_eq!((titles[0].y, titles[0].h), (3, 17));
    let first_name = s.panel.widgets.iter().find(|w| matches!(w.kind, Kind::Label { .. })).expect("name");
    assert_eq!(first_name.y, 28);
    let ids: hashbrown::HashSet<u32> = titles.iter().map(|w| w.id).collect();
    assert_eq!(ids.len(), titles.len(), "one id per category: the focus is found again");
    m.key(&gui, &mut o, KeyCode::Tab, NO_MOD);
    let s = &m.stack[0];
    assert_eq!(s.panel.focus.map(|i| s.panel.widgets[i].id), Some(titles_first_id(s)));
}

fn titles_first_id(s: &Screen) -> u32 {
    s.panel.widgets.iter().find(|w| matches!(w.kind, Kind::Title)).expect("title").id
}

/// A screen built again (value changed, world state received) keeps its focus where it was.
#[test]
fn rebuilt_screen_keeps_its_focus() {
    let Some((_e, gui)) = interface() else { return };
    let mut o = Options::default();
    let mut m = menus(&[Id::Social]);
    m.layout(&gui, &o);
    let focus = |m: &Menus| {
        let p = &m.stack[0].panel;
        p.focus.map(|i| p.widgets[i].id)
    };
    assert_eq!(focus(&m), Some(SEARCH), "new screen");
    m.stack[0].panel.focus_widget(DONE);
    m.rebuild();
    m.layout(&gui, &o);
    assert_eq!(focus(&m), Some(DONE));
    m.key(&gui, &mut o, KeyCode::KeyP, NO_MOD);
    assert!(!m.is_open(), "its own key closes the social interactions");
    let mut m = menus(&[Id::Social]);
    m.key(&gui, &mut o, KeyCode::KeyP, NO_MOD);
    assert!(m.is_open(), "the search field takes the letter");
}

/// Focus of the pause menu once the screen over it is closed: none after the mouse, the first button
/// after the keyboard, never the button that opened that screen. A resize follows the same rule.
#[test]
fn pause_menu_starts_over_on_return() {
    let Some((_e, mut gui)) = interface() else { return };
    let mut o = Options::default();
    let mut m = menus(&[Id::Pause]);
    let focus = |m: &Menus| {
        let p = &m.stack.last().expect("screen").panel;
        p.focus.map(|i| p.widgets[i].id)
    };
    // Mouse: click on "Options...", Escape.
    m.layout(&gui, &o);
    let (x, y, ..) = m.stack[0].panel.get(OPTIONS).map(|w| m.stack[0].panel.rect(w)).expect("options");
    let at = ((x + 5) as f32, (y + 5) as f32);
    m.motion(&gui, &mut o, at);
    m.press(&gui, &mut o, at, 0, false);
    m.release(&gui, &mut o);
    assert_eq!(m.top(), Some(Id::Options));
    m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
    m.layout(&gui, &o);
    assert_eq!((m.top(), focus(&m)), (Some(Id::Pause), None));
    // Keyboard: Options opened from its focused button, a control reached with Tab, Escape.
    m.key(&gui, &mut o, KeyCode::Tab, NO_MOD);
    m.stack[0].panel.focus_widget(OPTIONS);
    m.key(&gui, &mut o, KeyCode::Enter, NO_MOD);
    assert_eq!(m.top(), Some(Id::Options));
    m.key(&gui, &mut o, KeyCode::Tab, NO_MOD);
    m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
    // A change of the world state meanwhile does not lose the rule.
    m.rebuild();
    m.layout(&gui, &o);
    assert_eq!((m.top(), focus(&m)), (Some(Id::Pause), Some(RETURN)));
    // Built again in place: the focus stays. Resized: back to the first button.
    m.stack[0].panel.focus_widget(OPTIONS);
    m.rebuild();
    m.layout(&gui, &o);
    assert_eq!(focus(&m), Some(OPTIONS));
    gui.begin(1000, 700);
    m.layout(&gui, &o);
    assert_eq!(focus(&m), Some(RETURN));
}

/// Escape in the game opens the pause menu without any focus, and is not a use of the keyboard: a
/// screen opened with the mouse and left with Escape gives none either. Tab, then the first button.
#[test]
fn escape_in_the_game_gives_no_focus() {
    let Some((_e, gui)) = interface() else { return };
    let mut o = Options::default();
    let mut m = Menus::default();
    let focus = |m: &Menus| {
        let p = &m.stack.last().expect("screen").panel;
        p.focus.map(|i| p.widgets[i].id)
    };
    m.open_over_game(Id::Pause);
    m.layout(&gui, &o);
    assert_eq!(focus(&m), None);
    for k in [KeyCode::Enter, KeyCode::Space] {
        let out = m.key(&gui, &mut o, k, NO_MOD);
        assert!(m.top() == Some(Id::Pause) && out.is_empty(), "{k:?} presses nothing");
    }
    // Enter and Space are uses of the keyboard, even without effect; the click makes the mouse the
    // last input again.
    assert!(std::mem::take(&mut m.stack[0].panel.keyboard));
    m.handle(&gui, &mut o, vec![Event::Press(OPTIONS)]);
    m.layout(&gui, &o);
    assert_eq!((m.top(), focus(&m)), (Some(Id::Options), None));
    m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
    m.layout(&gui, &o);
    assert_eq!((m.top(), focus(&m)), (Some(Id::Pause), None));
    m.key(&gui, &mut o, KeyCode::Tab, NO_MOD);
    assert_eq!(focus(&m), Some(RETURN));
    m.handle(&gui, &mut o, vec![Event::Press(OPTIONS)]);
    m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
    m.layout(&gui, &o);
    assert_eq!((m.top(), focus(&m)), (Some(Id::Pause), Some(RETURN)));
}

/// Game rules changed then left with Escape: the question has a focus after Tab or an arrow only.
#[test]
fn escape_from_the_rules_is_not_a_navigation() {
    let Some((_e, gui)) = interface() else { return };
    for tab in [false, true] {
        let mut o = Options::default();
        let mut m = menus(&[Id::GameRules]);
        m.world.edits.push(("minecraft:keep_inventory".into(), "true".into()));
        m.layout(&gui, &o);
        if tab {
            m.key(&gui, &mut o, KeyCode::Tab, NO_MOD);
        }
        m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
        m.layout(&gui, &o);
        assert_eq!(m.top(), Some(Id::Confirm(Confirm::DiscardRules)));
        assert_eq!(m.stack.last().expect("screen").panel.focus.is_some(), tab);
    }
}

/// Every other screen comes back without any focus, whatever the last input; the statistics and the
/// advancements, drawn over the menus, leave the pause menu like any other screen.
#[test]
fn option_screens_come_back_without_focus() {
    let Some((_e, gui)) = interface() else { return };
    let mut o = Options::default();
    for (under, over) in [
        (Id::Options, Id::Sounds),
        (Id::Controls, Id::Mouse),
        (Id::Language, Id::Font),
        (Id::Social, Id::Confirm(Confirm::Link)),
    ] {
        let mut m = Menus::default();
        m.open(under, true);
        m.layout(&gui, &o);
        assert!(m.stack[0].panel.focus.is_some(), "{under:?}: initial focus");
        m.open(over, true);
        m.layout(&gui, &o);
        m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
        m.layout(&gui, &o);
        assert_eq!((m.top(), m.stack[0].panel.focus), (Some(under), None));
    }
    let mut m = Menus::default();
    m.open(Id::Pause, true);
    m.layout(&gui, &o);
    m.stack[0].panel.focus_widget(STATS);
    m.returned(true);
    m.layout(&gui, &o);
    assert_eq!(m.stack[0].panel.focus, Some(0));
}

/// A fullscreen mode the screen does not offer (launcher's 60 Hz) reads "Current", like its slider.
#[test]
fn mode_not_offered_reads_current() {
    use crate::video::{VideoMode, label_args};
    let of_launcher = VideoMode { width: 1920, height: 1080, bits: [8; 3], refresh: 60.0 };
    let offered = [VideoMode { refresh: 59.94, ..of_launcher }];
    assert_eq!(label_args(&offered, &of_launcher.write()), None);
    assert_eq!(label_args(&offered, &offered[0].write()).map(|a| a[2].clone()), Some("59.94".into()));
}

/// Buttons of a social row: the tooltip waits for half a second under the mouse.
#[test]
fn social_tooltip_waits_half_a_second() {
    let Some((e, mut gui)) = interface() else { return };
    let o = Options::default();
    let mut m = menus(&[Id::Social]);
    // Identifier of this test only: the hidden players are shared by the whole process.
    let uuid = 0x4d33_3601_0000_4000_8000_0000_0000_0000;
    m.world.set_players(vec![crate::world_options::Player { uuid, name: "Amy".into() }]);
    m.layout(&gui, &o);
    let p = &mut m.stack[0].panel;
    // Out of the search field, whose cursor blinks.
    p.focus_widget(DONE);
    let hide = p.widgets.iter().find(|w| w.tooltip_delay > 0.0).expect("button of the row");
    let (x, y, ..) = p.rect(hide);
    let mouse = Some(((x + 10) as f32, (y + 10) as f32));
    let mut frame = |time: f64| {
        gui.begin(1280, 720);
        m.draw(&mut gui, &e.queue, &o, mouse, time, &mut |_, _, _, _| {});
        crate::gui::tests_opt::layer_bytes(&gui)
    };
    let first = frame(10.0);
    assert!(frame(10.45) == first, "too early");
    assert!(frame(10.55) != first, "tooltip shown");
    // Clicked, the button gives way to the other one of the pair, whose own half second starts.
    let mut o = Options::default();
    let id = m.stack[0].panel.widgets.iter().find(|w| w.tooltip_delay > 0.0).map(|w| w.id).expect("button of the row");
    m.handle(&gui, &mut o, vec![Event::Press(id)]);
    let mut frame = |time: f64| {
        gui.begin(1280, 720);
        m.draw(&mut gui, &e.queue, &o, mouse, time, &mut |_, _, _, _| {});
        crate::gui::tests_opt::layer_bytes(&gui)
    };
    let first = frame(20.0);
    let early = frame(20.45) == first;
    let late = frame(20.55) != first;
    rc_client::chat::set_hidden(uuid, false);
    assert!(early && late, "waits again: {early}, then shown: {late}");
}

// ---------- Demo ----------

/// Time left in the demo, at the tick rate of the server.
#[test]
fn demo_shows_the_time_left() {
    let at = |time, rate| crate::hud_extra::demo_text(time, rate);
    let left = |s: &str| rc_text::Component::translate("demo.remainingTime", vec![rc_text::Arg::Text(s.into())]);
    assert_eq!(at(0, 20.0), left("01:40:25"));
    assert_eq!(at(0, 40.0), left("50:12"));
    assert_eq!(at(120_499, 20.0), left("00:00"));
    for over in [120_500, 200_000] {
        assert_eq!(at(over, 20.0), rc_text::Component::translate("demo.demoExpired", Vec::new()));
    }
    assert_eq!(crate::hud_extra::effect_rows(false), (1.0, 27.0));
    assert_eq!(crate::hud_extra::effect_rows(true), (16.0, 42.0), "under the time left");
}

/// Welcome received while the world still loads: it takes the place of the loading screen, which would
/// otherwise stay for good over the game it pauses. The loading goes on unseen and its end, told to the
/// server, still waits for the terrain and for the delay of a new world.
#[test]
fn demo_welcome_replaces_the_loading_screen() {
    use crate::pause::{Top, paused};
    assert!(paused(true, false, Top::Menu { social: false }), "the welcome pauses the game");
    let hour = std::time::Duration::from_secs(3600);
    let mut f = crate::front::Front::new(Vec::new(), "x".into());
    f.close_delay = hour;
    f.enter_world();
    f.leave_loading(false);
    assert!(!f.is_open(), "the welcome is seen and gets the input");
    // Welcome closed, game running again.
    assert!(!f.loading_done(true), "chunks not announced yet");
    f.chunks_started();
    assert!(!f.loading_done(false), "terrain not ready");
    assert!(!f.loading_done(true), "delay of a new world");
    f.close_delay = std::time::Duration::ZERO;
    assert!(f.loading_done(false), "ready once and for all");
    assert!(!f.is_open());
    // Over: what follows is the state of the terrain alone, as without a loading.
    assert!(!f.loading_done(false) && f.loading_done(true));
    f.leave_loading(false);
    assert!(!f.back_to_loading(), "nothing to go back to");
}

/// The welcome does not give the loading screen back, a dialog opened then closed after it neither.
#[test]
fn demo_welcome_drops_the_loading_screen_for_good() {
    let mut f = crate::front::Front::new(Vec::new(), "x".into());
    f.enter_world();
    f.leave_loading(false);
    f.leave_loading(true);
    assert!(!f.back_to_loading() && !f.is_open(), "dialog after the welcome");
    // Welcome in place of a dialog that had replaced the loading screen.
    f.enter_world();
    f.leave_loading(true);
    f.leave_loading(false);
    assert!(!f.back_to_loading() && !f.is_open());
    f.chunks_started();
    assert!(f.loading_done(true), "the loading still ends");
}

/// A dialog also replaces the loading screen, which comes back if it closes before the end.
#[test]
fn dialog_gives_the_loading_screen_back() {
    let mut f = crate::front::Front::new(Vec::new(), "x".into());
    f.enter_world();
    f.leave_loading(true);
    assert!(!f.is_open());
    assert!(f.back_to_loading() && f.is_open());
    f.chunks_started();
    assert!(f.loading_done(true) && !f.is_open());
    // The next loading never mixes with one left unseen.
    f.enter_world();
    f.chunks_started();
    f.leave_loading(true);
    f.respawn_loading(crate::front::LoadReason::Other);
    assert!(f.is_open() && !f.loading_done(true), "chunks of the new world not announced");
}

/// Welcome of the demo: title, controls with the keys of the player, presentation, two buttons; "buy"
/// asks about the link in its place, then the game comes back.
#[test]
fn demo_welcome_window() {
    let Some((_e, gui)) = interface() else { return };
    let mut o = Options::default();
    let mut m = menus(&[Id::Confirm(Confirm::DemoIntro)]);
    m.world.demo_keys = ["W1", "A2", "S3", "D4", "J5", "E6"].map(str::to_owned);
    m.layout(&gui, &o);
    let p = &m.stack[0].panel;
    let lines: Vec<String> =
        p.widgets.iter().filter(|w| matches!(w.kind, Kind::Label { .. })).map(|w| text(&w.msg)).collect();
    let all = lines.join(" ");
    let places: Vec<usize> = ["W1", "A2", "S3", "D4", "J5", "E6"]
        .iter()
        .map(|k| all.find(k).unwrap_or_else(|| panic!("{k}: {all}")))
        .collect();
    assert!(places.is_sorted(), "{all}");
    let buttons: Vec<&Widget> = p.widgets.iter().filter(|w| matches!(w.kind, Kind::Button)).collect();
    let middle = gui.width as i32 / 2;
    let boxes: Vec<_> = buttons.iter().map(|w| (w.x, w.w, w.h)).collect();
    assert_eq!(boxes, [(middle - 107, 104, 20), (middle + 3, 104, 20)]);
    let buy = buttons[0].id;
    let out = m.handle(&gui, &mut o, vec![Event::Press(buy)]);
    assert!(!out.iter().any(|a| matches!(a, Action::Resume)));
    assert_eq!((m.stack.len(), m.top()), (1, Some(Id::Confirm(Confirm::Link))));
    assert_eq!(m.world.url, "https://aka.ms/BuyMinecraftJava");
    let out = m.key(&gui, &mut o, KeyCode::Escape, NO_MOD);
    assert!(!m.is_open() && out.iter().any(|a| matches!(a, Action::Resume)), "back to the game");
}
