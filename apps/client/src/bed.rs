//! Bed, spyglass and remaining game events (`docs/specs/end-sleep-spectator.md`):
//! local player lying down (position in the bed, camera turned toward the foot of the bed, fade to black),
//! "in bed" chat with the "Leave Bed" button, field of view of the bow and of the
//! spyglass, game events 0, 4, 5, 6, 9, 10, 12.

use rc_text::Component;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::commands::Key;
use crate::gui::Gui;

#[derive(Default)]
pub struct Bed {
    /// The open chat is the bed's (Esc = get up).
    pub in_bed_chat: bool,
    /// "Leave Bed" has the focus (clicked, or reached with the up arrow): the field gets nothing
    /// any more until it is clicked, like in the game.
    pub leave_focused: bool,
    /// Bed where the player was placed (once per lying down).
    placed: Option<[i32; 3]>,
    /// Event 12: crafting limited to known recipes (no visible effect on the client).
    pub limited_crafting: bool,
    /// Keyboard-less test (`RUSTCRAFT_M5TEST="wait:100;spec:1;mid;wheel:1;win:space:1;bedclick"`),
    /// current step and wait.
    test: Option<(Vec<Vec<String>>, usize, u32)>,
    test_read: bool,
    /// "Leave Bed" label and the language table it was resolved with (resolved again when the
    /// table changes).
    label: Option<(std::sync::Arc<rc_text::Lang>, Vec<rc_text::StyledChar>)>,
}

/// "Leave Bed" button: 200 × 20 centered, 40 px above the bottom.
fn button_rect(gui_w: f32, gui_h: f32) -> [f32; 4] {
    let x = (gui_w as i32 / 2 - 100) as f32;
    let y = gui_h - 40.0;
    [x, y, x + 200.0, y + 20.0]
}

/// Demo help (game event 5, values 101 to 104): keys set by the player,
/// named by `key` (name of the options key, e.g. `key.forward`).
fn demo_message(param: f32, key: impl Fn(&str) -> String) -> Option<Component> {
    let keys = |names: &[&str]| names.iter().map(|n| rc_text::Arg::Text(key(n))).collect();
    let (msg, names): (&str, &[&str]) = match param {
        101.0 => ("demo.help.movement", &["key.forward", "key.left", "key.back", "key.right"]),
        102.0 => ("demo.help.jump", &["key.jump"]),
        103.0 => ("demo.help.inventory", &["key.inventory"]),
        104.0 => ("demo.day.6", &["key.screenshot"]),
        _ => return None,
    };
    Some(Component::translate(msg, keys(names)))
}

#[test]
fn demo_help_names_the_bound_keys() {
    let key = |k: &str| format!("<{k}>");
    let arg = |k: &str| rc_text::Arg::Text(format!("<{k}>"));
    assert_eq!(
        demo_message(101.0, key),
        Some(Component::translate(
            "demo.help.movement",
            vec![arg("key.forward"), arg("key.left"), arg("key.back"), arg("key.right")]
        ))
    );
    assert_eq!(demo_message(104.0, key), Some(Component::translate("demo.day.6", vec![arg("key.screenshot")])));
    assert_eq!(demo_message(100.0, key), None);
}

/// A "Leave Bed" label wider than the button (a long translation) scrolls within it instead of
/// stopping the client; the label is resolved once per language table. Without an installed game
/// or a GPU: skipped.
#[test]
fn long_leave_bed_label_scrolls_and_is_kept_per_language() {
    use crate::gui::tests_opt;
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    let table = |label: &str| {
        let json = format!(r#"{{"multiplayer.stopSleeping": "{label}"}}"#);
        std::sync::Arc::new(rc_text::Lang::load(json.as_bytes(), None, None))
    };
    gui.lang = table(&"W".repeat(60));
    let mut bed = Bed { in_bed_chat: true, ..Default::default() };
    for time in [0.0, 1.5] {
        bed.draw(&mut gui, &e.queue, None, true, time);
    }
    let (_, label) = bed.label.as_ref().expect("label resolved");
    assert!(rc_text::width(&gui, label) > 196, "the label must not fit in the button");
    let kept = label.as_ptr();
    bed.draw(&mut gui, &e.queue, None, true, 2.0);
    assert_eq!(bed.label.as_ref().map(|(_, l)| l.as_ptr()), Some(kept), "label resolved again");
    gui.lang = table("Up");
    bed.draw(&mut gui, &e.queue, None, true, 2.0);
    let text: String = bed.label.as_ref().expect("label").1.iter().map(|c| c.c).collect();
    assert_eq!(text, "Up");
}

/// What the in-bed chat makes of a key before the ordinary chat sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BedKey {
    /// For the ordinary chat.
    Pass,
    /// Nothing happens: "Leave Bed" has the focus and does not use this key.
    Swallow,
    /// Asks to get up.
    Leave,
    /// Presses "Leave Bed" (its click sound, then asks to get up).
    Press,
}

impl Bed {
    /// "Leave Bed" is on screen and contains `m`, in an interface of `size` units.
    pub(crate) fn over_button(&self, size: (f32, f32), m: (f32, f32)) -> bool {
        let r = button_rect(size.0, size.1);
        self.in_bed_chat && m.0 >= r[0] && m.1 >= r[1] && m.0 < r[2] && m.1 < r[3]
    }

    /// "Leave Bed" has the focus: what is typed goes nowhere.
    pub(crate) fn typing_blocked(&self) -> bool {
        self.in_bed_chat && self.leave_focused
    }

    /// Key of the open chat (`list`: the suggestion list is shown, `draft`: the field holds an
    /// untouched draft). The list comes first, as in every chat; the up arrow recalls a message and
    /// gives the focus to "Leave Bed" at once, the button above the field.
    pub(crate) fn key(&mut self, list: bool, draft: bool, k: &Key) -> BedKey {
        let for_list = matches!(k, Key::Up | Key::Down | Key::Tab { .. } | Key::Escape);
        if !self.in_bed_chat || list && for_list {
            return BedKey::Pass;
        }
        match k {
            Key::Escape => return BedKey::Leave,
            Key::Up => self.leave_focused = true,
            Key::Down | Key::PageUp | Key::PageDown => {}
            Key::Backspace | Key::BackspaceWord if draft => {}
            Key::Enter if self.leave_focused => return BedKey::Press,
            Key::Text(t) if self.leave_focused && t == " " => return BedKey::Press,
            _ if self.leave_focused => return BedKey::Swallow,
            _ => {}
        }
        BedKey::Pass
    }

    /// Button drawing (in-bed chat open); `mouse` in GUI pixels, `time` in seconds (scrolling of
    /// a label wider than the button).
    pub fn draw(&mut self, gui: &mut Gui, queue: &wgpu::Queue, mouse: Option<(f32, f32)>, chat_open: bool, time: f64) {
        if !(self.in_bed_chat && chat_open) {
            return;
        }
        let r = button_rect(gui.width, gui.height);
        let hovered = mouse.is_some_and(|m| self.over_button((gui.width, gui.height), m));
        crate::widgets::button_cursor(hovered, true);
        gui.next_layer();
        let sprite = if hovered || self.leave_focused { "widget/button_highlighted" } else { "widget/button" };
        gui.sprite(sprite, r[0], r[1], 200.0, 20.0, 0xffff_ffff);
        if !self.label.as_ref().is_some_and(|(lang, _)| std::sync::Arc::ptr_eq(lang, &gui.lang)) {
            let c = Component::translate("multiplayer.stopSleeping", vec![]);
            self.label = Some((gui.lang.clone(), rc_text::styled_chars(&rc_text::flatten(&c, &gui.lang))));
        }
        let Some((_, label)) = &self.label else { return };
        // Like every button: centred when it fits, scrolling within the margins otherwise.
        let (x, y) = (r[0] as i32, r[1] as i32);
        crate::widgets::scrolling_text(gui, queue, label, x + 2, y, x + 198, y + 20, 0xffff_ffff, time);
    }
}

/// Height of what a player lies on in the bed whose head is at `head`: the top of that block, but
/// of the foot for the straw bed, whose head carries a higher pillow. None without a bed there, or
/// without the foot of a straw one.
fn lying_height(data: &rc_data::VersionData, head: [i32; 3], state_at: impl Fn([i32; 3]) -> u32) -> Option<f64> {
    let mut on = state_at(head);
    let block = data.block_of(on)?;
    if block.name == "minecraft:straw_bed" {
        let prop = |state: u32, name: &str| data.state_properties(state).find(|(n, _)| *n == name).map(|(_, v)| v);
        if prop(on, "part") == Some("head") {
            let [x, y, z] = head;
            let foot = state_at(match prop(on, "facing")? {
                "north" => [x, y, z + 1],
                "south" => [x, y, z - 1],
                "west" => [x + 1, y, z],
                _ => [x - 1, y, z],
            });
            if data.block_of(foot).is_none_or(|b| b.name != block.name) || prop(foot, "part") != Some("foot") {
                return None;
            }
            on = foot;
        }
    }
    data.shape(data.state(on)?.outline).iter().map(|b| b.max[1]).reduce(f64::max)
}

/// The camera height over a straw bed is that of its foot (4/16), not of its pillow (5/16); an
/// ordinary bed is as high at both ends.
#[test]
fn a_sleeper_lies_on_the_foot_of_a_straw_bed() {
    let data = rc_testdata::version_data().expect("26.3 version data missing");
    let state = |name: &str, part: &str, facing: &str| {
        (0..data.states.len() as u32)
            .find(|&s| {
                let has = |n: &str, v: &str| data.state_properties(s).any(|p| p == (n, v));
                data.block_of(s).is_some_and(|b| b.name == name) && has("part", part) && has("facing", facing)
            })
            .expect("bed state")
    };
    let head = [4, 64, -3];
    for (facing, foot) in [("north", [4, 64, -2]), ("south", [4, 64, -4]), ("west", [5, 64, -3]), ("east", [3, 64, -3])] {
        let lying = |name: &str, with_foot: bool| {
            lying_height(&data, head, |at| match at {
                at if at == head => state(name, "head", facing),
                at if at == foot && with_foot => state(name, "foot", facing),
                _ => 0,
            })
        };
        assert_eq!(lying("minecraft:straw_bed", true), Some(0.25), "straw bed facing {facing}");
        assert_eq!(lying("minecraft:straw_bed", false), None, "half a straw bed holds nobody");
        assert_eq!(lying("minecraft:red_bed", true), Some(0.5625), "bed facing {facing}");
    }
}

/// First-person camera of a sleeper: above their eyes by this much.
pub(crate) const BED_VIEW_RAISE: f64 = 0.15;

impl crate::App {
    /// Bed occupied by the local player (data 14 of the living entity).
    pub(crate) fn sleeping_pos(&self) -> Option<[i32; 3]> {
        self.entities.me.as_ref()?.sleeping_pos()
    }

    /// Spyglass in use, seen in first person.
    pub(crate) fn scoping_first_person(&self) -> bool {
        self.hud.more.scoping && !self.camera.view.detached() && !self.free_cam
    }

    /// Hand hidden: whoever the camera is on lying down, spyglass in use, end screen.
    pub(crate) fn m5_hide_hand(&self) -> bool {
        let bed = self.looked_through().map_or_else(|| self.sleeping_pos(), crate::entities::Entity::sleeping_pos);
        bed.is_some() || self.scoping_first_person() || self.win.is_some()
    }

    fn any_screen(&self) -> bool {
        self.chat.input.is_some()
            || self.screens.open
            || self.menus.is_open()
            || self.death.is_some()
            || self.win.is_some()
            || self.creative_ui.open
            || self.exact.dialog.is_some()
            || self.special.overlay.is_some()
            || self.progress.screen.is_some()
            || self.debug.options_open()
    }

    /// One tick: sleep counter, player placed in the bed, in-bed chat, item in use.
    pub(crate) fn bed_tick(&mut self) {
        self.m5_test_tick();
        let pos = self.sleeping_pos();
        self.hud.more.tick_sleep(pos.is_some());
        if self.env.game_mode != 3 && self.spectator.active() {
            self.spectator.close();
        }
        self.spectator.game_modes(&self.players);
        if pos.is_some() {
            // The head lies straight in the bed, wherever the player looked when lying down.
            self.pitch = 0.0;
            self.player.pitch = 0.0;
        }
        match pos {
            Some(p) if self.bed.placed != Some(p) => {
                // Feet at the center of the bed, at its height + 0.125.
                let view = crate::environ::WorldView {
                    grid: &self.world.grid,
                    min_y: self.world.min_y,
                    height: self.world.height,
                };
                if let Some(h) = lying_height(&self.data, p, |c| view.state(c[0], c[1], c[2])) {
                    let feet = [f64::from(p[0]) + 0.5, f64::from(p[1]) + h + 0.125, f64::from(p[2]) + 0.5];
                    self.player.pos = feet;
                    self.player.vel = [0.0; 3];
                    self.prev_pos = feet;
                    self.bed.placed = Some(p);
                }
            }
            None => self.bed.placed = None,
            _ => {}
        }
        // In-bed chat: opened when nothing else is; on waking, kept only if it
        // holds typed text (a draft resumed as is closes too), otherwise closed.
        if self.bed.in_bed_chat {
            if self.chat.input.is_none() {
                self.bed.in_bed_chat = false;
            } else if pos.is_none() {
                self.bed.in_bed_chat = false;
                if self.chat.input.as_ref().is_some_and(crate::chat::Input::closes_on_wake) {
                    self.cmd.close(&mut self.chat);
                    self.chat.close();
                    // A server dialog may be over the chat.
                    if self.pause_top() == crate::pause::Top::None {
                        self.grab(true);
                    }
                }
            }
        } else if pos.is_some() && !self.any_screen() && self.positioned {
            self.chat.open("");
            self.commands_refresh();
            self.cmd.open(&mut self.chat);
            self.commands_send();
            self.keys.clear();
            self.grab(false);
            self.bed.in_bed_chat = true;
            self.bed.leave_focused = false;
        }
        // Item in use: field of view (bow, spyglass) and spyglass overlay.
        let using = self
            .act
            .using
            .as_ref()
            .map(|u| (self.item_names.get(u.item as usize).map_or("", String::as_str), u.duration - u.remaining));
        self.camera.use_fov = crate::camera::UseFov::of(using);
        self.hud.more.scoping = matches!(using, Some(("minecraft:spyglass", _)));
    }

    /// Step of the test script `RUSTCRAFT_M5TEST` (one per tick, after `wait:n`).
    pub(crate) fn m5_test_tick(&mut self) {
        if !self.bed.test_read {
            self.bed.test_read = true;
            self.bed.test = rc_data::env_str!("RUSTCRAFT_M5TEST").map(|s| {
                let steps = s.split(';').filter(|x| !x.is_empty()).map(|x| x.split(':').map(str::to_owned).collect());
                (steps.collect(), 0, 0)
            });
        }
        let Some((steps, at, wait)) = &mut self.bed.test else { return };
        if *wait > 0 {
            *wait -= 1;
            return;
        }
        let Some(step) = steps.get(*at).cloned() else { return };
        *at += 1;
        let arg = |i: usize| step.get(i).map_or("", String::as_str);
        let num = |i: usize| arg(i).parse::<i32>().unwrap_or(0);
        eprintln!("test M5: {}", step.join(":"));
        match step[0].as_str() {
            "wait" => *wait = num(1) as u32,
            "spec" => self.spectator_hotbar((num(1) - 1).clamp(0, 8) as usize),
            "mid" => {
                let a = self.spectator.action_key(&self.players, &self.scores);
                self.spectator_act(a);
            }
            "wheel" => self.spectator.scroll(num(1)),
            // End screen key: `win:space:1` (press) / `win:space:0` (release).
            "win" => {
                let k = match arg(1) {
                    "space" => KeyCode::Space,
                    "up" => KeyCode::ArrowUp,
                    "ctrl" => KeyCode::ControlLeft,
                    _ => KeyCode::Escape,
                };
                if let Some(w) = &mut self.win
                    && w.key(k, num(2) == 1)
                {
                    self.close_win_screen();
                }
            }
            // A click in the middle of "Leave Bed", through the whole chat.
            "bedbutton" if self.bed.in_bed_chat => {
                if let Some(r) = &self.renderer {
                    let [x0, y0, x1, y1] = button_rect(r.gui.width, r.gui.height);
                    self.chat_click_at(((x0 + x1) / 2.0, (y0 + y1) / 2.0), true, false);
                }
            }
            "bedesc" if self.bed.in_bed_chat => self.wake_up(),
            "cmd" => {
                let _ = self.session.link.send_command(&step[1..].join(":"));
            }
            "f5" => self.camera.view = self.camera.view.next(),
            // Capture now (with `RUSTCRAFT_CAPTURE`), then quit.
            "shot" => {
                let now = self.started.elapsed().as_secs_f64();
                if let Some(c) = &mut self.capture {
                    c.1 = now;
                }
            }
            _ => {}
        }
    }

    /// Lying down in first person: camera at the eyes (0.2) + 0.15, turned toward the foot of the bed.
    pub(crate) fn bed_shot(&self) -> Option<crate::camera::Shot> {
        if self.camera.view.detached() {
            return None;
        }
        let yaw = self.bed_view_yaw(self.sleeping_pos()?);
        let f = self.player.pos;
        Some(crate::camera::Shot { pos: [f[0], f[1] + 0.2 + BED_VIEW_RAISE, f[2]], yaw, pitch: 0.0 })
    }

    /// Yaw of the first-person camera of whoever sleeps at `pos`: toward the foot of the bed, 0 if
    /// the block is not one.
    pub(crate) fn bed_view_yaw(&self, pos: [i32; 3]) -> f32 {
        let view =
            crate::environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
        let state = view.state(pos[0], pos[1], pos[2]);
        let is_bed = self.data.block_of(state).is_some_and(|b| b.name.ends_with("_bed"));
        let facing = self.data.state_properties(state).find(|(n, _)| is_bed && *n == "facing").map(|(_, v)| v);
        match facing {
            Some("south") => -180.0,
            Some("west") => -90.0,
            Some("east") => 90.0,
            _ => 0.0,
        }
    }

    /// Entity event of the local player: wake-up (animation 0) → fade-out.
    pub(crate) fn bed_entity_event(&mut self, e: &rc_client::EntityEvent) {
        if let rc_client::EntityEvent::Animate { id, action: 0 } = *e
            && id == self.player_id
        {
            self.hud.more.sleep_timer = 100;
        }
    }

    /// "Leave Bed" pressed, with the mouse or the keyboard: click sound, then getting up asked for.
    pub(crate) fn leave_bed(&mut self) {
        self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
        self.wake_up();
    }

    /// Asks the server to get up (the in-bed chat closes once it does).
    pub(crate) fn wake_up(&mut self) {
        let _ = self.session.link.send_player_command(rc_client::link::action::STOP_SLEEPING);
    }

    /// Game events with no effect on the weather (`main.rs`: `GameEvent` arm).
    pub(crate) fn m5_game_event(&mut self, kind: u8, param: f32) {
        let eye = [self.player.pos[0], self.player.pos[1] + self.player.eye_height(), self.player.pos[2]];
        let feet = self.player.pos;
        let mut sound = |s: &str, cat, pos, vol, pitch| {
            if let Some(a) = self.audio.get() {
                a.play(s, cat, Some(pos), vol, pitch, None);
            }
        };
        use rc_audio::Category as C;
        match kind {
            0 => {
                let c = Component::translate("block.minecraft.spawn.not_valid", vec![]);
                self.chat.add_client_told(c, Some(crate::narrator::Source::SystemChat));
            }
            4 => self.open_win_screen(),
            5 if param == 0.0 => self.open_demo_intro(),
            5 => {
                let msg = self.renderer.as_ref().and_then(|r| {
                    let options = &self.options;
                    demo_message(param, |k| crate::options::key_label(&r.gui.lang, options.s(&format!("key_{k}"))))
                });
                if let Some(m) = msg {
                    self.chat.add_client(m);
                }
            }
            6 => sound("minecraft:entity.arrow.hit_player", C::Player, eye, 0.18, 0.45),
            9 => sound("minecraft:entity.puffer_fish.sting", C::Neutral, feet, 1.0, 1.0),
            10 => {
                // Elder guardian's curse: its model in front of the camera whatever the parameter,
                // its cry only for 1.
                if (param + 0.5).floor() as i32 == 1 {
                    sound("minecraft:entity.elder_guardian.curse", C::Hostile, feet, 1.0, 1.0);
                }
                let o = crate::particles::Options::default();
                self.particles.spawn(crate::particles::Kind::ElderGuardian, &o, feet, [0.0; 3]);
            }
            12 => self.bed.limited_crafting = param == 1.0,
            _ => {}
        }
    }

    /// Welcome of the demo, in place of the open screen, the loading one included (left open under a
    /// welcome that pauses the game, it would never close): like in the game, the server is not told
    /// that this one closed.
    fn open_demo_intro(&mut self) {
        let Some(r) = &self.renderer else { return };
        let options = &self.options;
        self.menus.world.demo_keys = ["forward", "left", "back", "right", "jump", "inventory"]
            .map(|k| crate::options::key_label(&r.gui.lang, options.s(&format!("key_key.{k}"))));
        self.leave_screen();
        self.bed.in_bed_chat = false;
        self.front.leave_loading(false);
        self.menus.close_all();
        self.menus.open(crate::menus::Id::Confirm(crate::menus::Confirm::DemoIntro), false);
        self.keys.clear();
        self.grab(false);
        self.debug.modifier_down = false;
    }

    /// Event 4: end screen (poem then credits), mouse released, chat closed.
    pub(crate) fn open_win_screen(&mut self) {
        let assets = self.assets.clone();
        self.win = Some(crate::win_screen::WinScreen::new(true, &self.local_name, |p| assets.read(p)));
        self.leave_screen();
        self.bed.in_bed_chat = false;
        self.keys.clear();
        self.grab(false);
        self.world_sounds.screen_music = Some("minecraft:music.credits");
    }

    /// End of the credits (or Esc): respawn requested, screen closed, music stopped.
    pub(crate) fn close_win_screen(&mut self) {
        if self.win.take().is_none() {
            return;
        }
        let _ = self.session.link.send_client_command(0);
        self.world_sounds.screen_music = None;
        if let Some(a) = self.audio.get() {
            a.stop(Some(rc_audio::Category::Music), Some("minecraft:music.credits"));
        }
        self.grab(true);
    }

    /// End screen keyboard (before everything else).
    pub(crate) fn win_key(&mut self, e: &WindowEvent) -> bool {
        let Some(w) = &mut self.win else { return false };
        if let WindowEvent::KeyboardInput { event, .. } = e
            && let PhysicalKey::Code(k) = event.physical_key
            && w.key(k, event.state == ElementState::Pressed)
        {
            self.close_win_screen();
        }
        matches!(e, WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. })
    }

    /// End screen tick: respawn once the scroll is finished.
    pub(crate) fn win_tick(&mut self) {
        if self.win.as_ref().is_some_and(|w| w.finished) {
            self.close_win_screen();
        }
    }
}
