//! Rebindable keys and game inputs (spec `keys.md`): action → key table read from
//! `options.txt` (`key_key.*`, mouse included), "pressed" state per action with toggles
//! (sneak, sprint, attack, use), global keys (fullscreen, capture), discrete
//! wheel, mouse rotation and cinematic camera, frame rate outside the game.

use hashbrown::HashSet;
use std::time::Instant;

use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::App;
use crate::options::{KEYS, Options};

/// Tags of a registry: (registry, [(tag, ids)]).
type RegistryTags = (String, Vec<(String, Vec<i32>)>);

thread_local! {
    /// Wheel options of the current event: discrete mode, sensitivity (§ 3.6).
    static WHEEL: std::cell::Cell<(bool, f64)> = const { std::cell::Cell::new((false, 1.0)) };
}

/// Wheel offsets of an event in notches (x, y), as the game hands them to every screen and to the
/// game: raw notches (a pixel delta counts 20 pixels per notch), then in discrete mode the sign of
/// each axis (an idle axis stays at zero), then the sensitivity.
pub(crate) fn wheel_offsets(delta: &MouseScrollDelta) -> (f64, f64) {
    let (x, y) = match *delta {
        MouseScrollDelta::LineDelta(x, y) => (f64::from(x), f64::from(y)),
        MouseScrollDelta::PixelDelta(p) => (p.x / 20.0, p.y / 20.0),
    };
    let (discrete, k) = WHEEL.with(std::cell::Cell::get);
    scale_wheel(x, y, discrete, k)
}

/// Event of a wheel turned by `notches` (up is positive), for the tests of the screens.
#[cfg(test)]
pub(crate) fn wheel_event(notches: f32) -> WindowEvent {
    WindowEvent::MouseWheel {
        device_id: winit::event::DeviceId::dummy(),
        delta: MouseScrollDelta::LineDelta(0.0, notches),
        phase: winit::event::TouchPhase::Moved,
    }
}

fn scale_wheel(x: f64, y: f64, discrete: bool, k: f64) -> (f64, f64) {
    if discrete { (rc_physics::signum(x) * k, rc_physics::signum(y) * k) } else { (x * k, y * k) }
}

/// Physical key or mouse button (0 left, 1 right, 2 middle, 3+ side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Input {
    Key(KeyCode),
    Mouse(u8),
}

// Indices of the assignments in `options::KEYS`.
pub const ATTACK: usize = 0;
pub const USE: usize = 1;
pub const FORWARD: usize = 2;
pub const LEFT: usize = 3;
pub const BACK: usize = 4;
pub const RIGHT: usize = 5;
pub const JUMP: usize = 6;
pub const SNEAK: usize = 7;
pub const SPRINT: usize = 8;
pub const DROP: usize = 9;
pub const INVENTORY: usize = 10;
pub const CHAT: usize = 11;
pub const PLAYERLIST: usize = 12;
pub const PICK: usize = 13;
pub const COMMAND: usize = 14;
pub const FRIENDS: usize = 15;
pub const SOCIAL: usize = 16;
pub const TOGGLE_GUI: usize = 17;
pub const SPECTATOR_SHADER: usize = 18;
pub const SCREENSHOT: usize = 19;
pub const PERSPECTIVE: usize = 20;
pub const SMOOTH_CAMERA: usize = 21;
pub const FULLSCREEN: usize = 22;
pub const SPECTATOR_OUTLINES: usize = 23;
pub const SPECTATOR_HOTBAR: usize = 24;
pub const SWAP: usize = 25;
/// Repeats the last recipe or trade in the screens that have one.
#[allow(dead_code, reason = "read by the inventory screens")]
pub const REPEAT_RECIPE: usize = 26;
pub const SAVE_TOOLBAR: usize = 27;
pub const LOAD_TOOLBAR: usize = 28;
pub const ADVANCEMENTS: usize = 29;
pub const QUICK_ACTIONS: usize = 30;
pub const HOTBAR: usize = 33;
/// Game assignments tracked here (the F3 debug keys stay in `debug_keys.rs`).
const N: usize = 42;
/// Screen, or menu of the spectator, that an action asks for in the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Opens {
    Advancements,
    Social,
    Friends,
    SpectatorMenu,
}

/// What the key of action `i` opens in the game, whatever it is bound to (§ 2).
pub(crate) fn opens(i: usize) -> Option<Opens> {
    match i {
        ADVANCEMENTS => Some(Opens::Advancements),
        SOCIAL => Some(Opens::Social),
        FRIENDS => Some(Opens::Friends),
        SPECTATOR_HOTBAR => Some(Opens::SpectatorMenu),
        _ => None,
    }
}

const DEBUG_OVERLAY: usize = 31;
const DEBUG_MODIFIER: usize = 32;

/// Named key (`key.keyboard.w`, `key.mouse.left`, `key.mouse.4`…); `None` if free.
pub fn parse(name: &str) -> Option<Input> {
    if let Some(m) = name.strip_prefix("key.mouse.") {
        return match m {
            "left" => Some(Input::Mouse(0)),
            "right" => Some(Input::Mouse(1)),
            "middle" => Some(Input::Mouse(2)),
            n => n.parse::<u8>().ok().filter(|&n| n >= 1).map(|n| Input::Mouse(n - 1)),
        };
    }
    crate::keynames::key_code(name).map(Input::Key)
}

/// Button number (0 left, 1 right, 2 middle, 3 back, 4 forward, others as is).
pub fn mouse_index(b: MouseButton) -> Option<u8> {
    match b {
        MouseButton::Left => Some(0),
        MouseButton::Right => Some(1),
        MouseButton::Middle => Some(2),
        MouseButton::Back => Some(3),
        MouseButton::Forward => Some(4),
        MouseButton::Other(n) => u8::try_from(n).ok(),
    }
}

/// What a key does in a container screen, on the hovered slot for all but `close`. It may do several
/// things at once: see `steps`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenKeys {
    /// Swap with this hotbar slot (40: the offhand).
    pub digit: Option<i8>,
    /// Drop, the whole stack with Ctrl.
    pub drop: Option<bool>,
    /// "Pick Block": clone.
    pub pick: bool,
    pub close: bool,
}

impl ScreenKeys {
    /// The clicks of the key, one after the other: the swap, then, on what the slot holds once swapped,
    /// "Pick Block" or else "Drop".
    pub(crate) fn steps(self) -> [ScreenKeys; 2] {
        [ScreenKeys { digit: self.digit, ..Default::default() }, ScreenKeys { digit: None, ..self }]
    }

    /// Button and mode of the click of one of the `steps` on the hovered slot. With an item held (`holds`)
    /// nothing is swapped, but dropping and cloning still click.
    pub(crate) fn click(&self, holds: bool) -> Option<(i8, i32)> {
        match self.digit {
            Some(to) if !holds => Some((to, 2)),
            _ if self.pick => Some((0, 3)),
            _ => self.drop.map(|all| (i8::from(all), 4)),
        }
    }
}

/// Smoothing of the cinematic camera (per axis): accumulated target, remaining to travel, inertia.
#[derive(Debug, Default, Clone, Copy)]
struct Smooth {
    target: f64,
    remaining: f64,
    last: f64,
}

impl Smooth {
    fn delta(&mut self, add: f64, time: f64) -> f64 {
        self.target += add;
        let mut d = self.target - self.remaining;
        let next = self.last + (d - self.last) * 0.5;
        let sign = rc_physics::signum(d);
        if sign * d > sign * self.last {
            d = next;
        }
        self.last = next;
        self.remaining += d * time;
        d * time
    }
}

/// State of the assignments: key of each action, pressed or not, toggles.
pub struct Binds {
    bound: [Option<Input>; N],
    /// Toggle mode (settings `toggleCrouch`, `toggleSprint`, `toggleAttack`, `toggleUse`).
    toggle: [bool; N],
    down: [bool; N],
    released_by_screen: [bool; N],
    /// Keys physically held down (all screens combined).
    phys: HashSet<KeyCode>,
    /// Cinematic camera (key `key.smoothCamera`, not saved).
    pub smooth_camera: bool,
    /// Aiming through the spyglass: rotation without the ×8 factor.
    turn: (f64, f64),
    smooth: (Smooth, Smooth),
    last_turn: Option<Instant>,
    focused: bool,
    /// Dialogs of the `quick_actions` tag (indices of the `minecraft:dialog` registry).
    quick_actions: Vec<i32>,
    /// Ticks of the `RUSTCRAFT_KEYTEST` demo.
    test_tick: u32,
}

impl Default for Binds {
    fn default() -> Self {
        Binds {
            bound: [None; N],
            toggle: [false; N],
            down: [false; N],
            released_by_screen: [false; N],
            phys: HashSet::new(),
            smooth_camera: false,
            turn: (0.0, 0.0),
            smooth: Default::default(),
            last_turn: None,
            // Without focus until the window has received it (`Focused(true)` event): the
            // raw mouse does not rotate the camera of a window left in the background.
            focused: false,
            quick_actions: Vec::new(),
            test_tick: 0,
        }
    }
}

/// Scene bench only (`RUSTCRAFT_BENCH_TURN`, degrees per second): the camera turns every frame as
/// with a steady mouse, focus or not, to measure the per-frame costs of a moving view (the bench's
/// server teleports turn it only 20 times a second). Read once.
fn bench_turn() -> Option<f64> {
    static RATE: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *RATE.get_or_init(|| rc_data::env_str!("RUSTCRAFT_BENCH_TURN").and_then(|v| v.parse().ok()))
}

/// Assignments that can toggle and whether their state comes back when a screen closes.
fn toggle_kind(i: usize) -> Option<(&'static str, bool)> {
    match i {
        SNEAK => Some(("toggleCrouch", true)),
        SPRINT => Some(("toggleSprint", true)),
        ATTACK => Some(("toggleAttack", true)),
        USE => Some(("toggleUse", false)),
        _ => None,
    }
}

impl Binds {
    /// Rereads the table from the settings (hot: the keys screen writes into `Options`).
    pub fn sync(&mut self, o: &Options) {
        for i in 0..N {
            let name = o.s(&KEY_OPTIONS[i]);
            let inp = if i == DEBUG_OVERLAY || i == DEBUG_MODIFIER { None } else { parse(name) };
            if self.bound[i] != inp {
                self.bound[i] = inp;
                self.down[i] = false;
            }
            self.toggle[i] = toggle_kind(i).is_some_and(|(opt, _)| o.b(opt));
        }
    }

    /// The input is that of action `i` (free key: never).
    pub fn is(&self, i: usize, inp: Input) -> bool {
        self.bound[i] == Some(inp)
    }

    /// Hotbar slots an input swaps the hovered one with in a container screen: 40 (the offhand) alone,
    /// else those of every hotbar key it is bound to.
    pub fn screen_swaps(&self, inp: Input) -> Vec<i8> {
        if self.is(SWAP, inp) {
            return vec![40];
        }
        (0..9i8).filter(|&i| self.is(HOTBAR + i as usize, inp)).collect()
    }

    /// Slot swapped by a key typed in the search field of the creative inventory: a digit, of the main
    /// row or of the keypad, which is also bound to a hotbar slot or to the offhand.
    pub(crate) fn search_swap(&self, k: KeyCode) -> Option<i8> {
        let digit = (KeyCode::Digit0..=KeyCode::Digit9).contains(&k)
            || (KeyCode::Numpad0..=KeyCode::Numpad9).contains(&k);
        if digit { self.screen_swaps(Input::Key(k)).first().copied() } else { None }
    }

    /// The action is held down (or activated, in toggle mode).
    pub fn down(&self, i: usize) -> bool {
        self.down[i]
    }

    /// Every player is outlined: a spectator holds the key of the outlines.
    pub(crate) fn outlines_players(&self, game_mode: i32) -> bool {
        game_mode == 3 && self.down[SPECTATOR_OUTLINES]
    }

    /// Held actions, bit `i` = `options::KEYS[i]` (debug keys included: never).
    pub fn down_mask(&self) -> u64 {
        self.down.iter().enumerate().fold(0, |m, (i, &d)| m | u64::from(d) << i)
    }

    /// Keyboard-less demos: forces the state of an action.
    pub fn force(&mut self, i: usize, on: bool) {
        self.down[i] = on;
    }

    /// Actions assigned to this input (several in case of a conflict: all act).
    pub fn matching(&self, inp: Input) -> impl Iterator<Item = usize> + '_ {
        (0..N).filter(move |&i| self.bound[i] == Some(inp))
    }

    fn set_down(&mut self, i: usize, on: bool) {
        if self.toggle[i] {
            if on {
                self.down[i] = !self.down[i];
            }
        } else {
            self.down[i] = on;
        }
    }

    /// Screen open, mouse released: nothing is held any more; an active toggle remembers it.
    pub fn release_all(&mut self) {
        for i in 0..N {
            if toggle_kind(i).is_some() && ((self.toggle[i] && self.down[i]) || self.released_by_screen[i]) {
                self.released_by_screen[i] = true;
            }
            self.down[i] = false;
        }
    }

    /// Back to the game: toggles restored, keyboard keys still held taken back.
    pub fn resume(&mut self) {
        for i in 0..N {
            if let Some((_, restore)) = toggle_kind(i) {
                let back = restore
                    && self.toggle[i]
                    && matches!(self.bound[i], Some(Input::Key(_)))
                    && self.released_by_screen[i];
                self.released_by_screen[i] = false;
                if back {
                    self.down[i] = true;
                }
            }
            if !self.toggle[i]
                && let Some(Input::Key(k)) = self.bound[i]
            {
                self.down[i] = self.phys.contains(&k);
            }
        }
    }

    /// Respawn: toggles reset to zero.
    pub fn reset_toggles(&mut self) {
        for i in 0..N {
            if toggle_kind(i).is_some() {
                self.down[i] = false;
            }
        }
    }

    /// Tags received: quick action dialogs.
    pub fn set_tags(&mut self, tags: &[RegistryTags]) {
        self.quick_actions.clear();
        if let Some((_, list)) = tags.iter().find(|(r, _)| r == "minecraft:dialog")
            && let Some((_, ids)) = list.iter().find(|(n, _)| n == "minecraft:quick_actions" || n == "quick_actions")
        {
            self.quick_actions = ids.clone();
        }
    }
}

/// Option names `key_<assignment>` (prepared once: no allocation per tick).
static KEY_OPTIONS: std::sync::LazyLock<Vec<String>> =
    std::sync::LazyLock::new(|| KEYS.iter().map(|k| format!("key_{}", k.0)).collect());

impl App {
    /// On every tick: table reread (hot reassignment), finished captures announced.
    pub(crate) fn keys_tick(&mut self) {
        self.binds.sync(&self.options);
        self.player.auto_jump = self.options.b("autoJump");
        self.player.sprint_window = self.options.i("sprintWindow").clamp(0, 10) as u32;
        self.screenshot_poll();
        self.keytest_tick();
    }

    /// Keyboard-less demo: `RUSTCRAFT_KEYTEST=<tick>:<+|->:<key>,…` (key in the
    /// options.txt format, `+` press, `-` release), ticks counted in game; presses
    /// go through the global keys then through the game, like the keyboard.
    fn keytest_tick(&mut self) {
        let Some(spec) = rc_data::env_os!("RUSTCRAFT_KEYTEST") else { return };
        if !self.positioned {
            return;
        }
        self.binds.test_tick += 1;
        let t = self.binds.test_tick;
        for step in spec.to_string_lossy().split(',') {
            let p: Vec<&str> = step.splitn(3, ':').collect();
            let [at, dir, name] = p[..] else { continue };
            if at.parse::<u32>().ok() != Some(t) {
                continue;
            }
            let Some(inp) = parse(name) else { continue };
            eprintln!("keys demo: {step}");
            let press = dir == "+";
            if let Input::Key(k) = inp {
                if press {
                    self.binds.phys.insert(k);
                } else {
                    self.binds.phys.remove(&k);
                }
            }
            if press && self.global_input(inp) {
                continue;
            }
            if press && !self.grabbed {
                self.grabbed = true;
            }
            self.game_input(inp, press);
        }
    }

    /// Any event, before the screens: physical keys, focus, then global keys (fullscreen,
    /// capture); true if the event is consumed. The activity of the inactivity limit is noted
    /// before, for every input event at once (`video.rs` `on_window_event`).
    pub(crate) fn keys_observe(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(k) = event.physical_key {
                    if event.state == ElementState::Pressed {
                        self.binds.phys.insert(k);
                        if !event.repeat {
                            return self.global_input(Input::Key(k));
                        }
                    } else {
                        self.binds.phys.remove(&k);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if *state == ElementState::Pressed
                    && let Some(b) = mouse_index(*button)
                {
                    return self.global_input(Input::Mouse(b));
                }
            }
            WindowEvent::MouseWheel { .. } => {
                // Read at each wheel event, before any screen or the game receives its offsets.
                WHEEL.with(|c| c.set((self.options.b("discrete_mouse_scroll"), self.options.f("mouseWheelSensitivity"))));
            }
            WindowEvent::Focused(f) => {
                self.binds.focused = *f;
                if !*f {
                    self.binds.phys.clear();
                }
            }
            _ => {}
        }
        false
    }

    /// Global keys (all screens, except F3 held): fullscreen, screenshot, and the friends list over the
    /// title screen and the pause menu.
    fn global_input(&mut self, inp: Input) -> bool {
        if self.debug.modifier_down {
            return false;
        }
        if self.binds.is(FULLSCREEN, inp) {
            let full = !self.options.b("fullscreen");
            self.options.set("fullscreen", crate::options::Val::B(full));
            self.save_options();
            self.apply_options();
            return true;
        }
        if self.binds.is(SCREENSHOT, inp) {
            self.take_screenshot();
            return true;
        }
        self.binds.is(FRIENDS, inp) && self.friends_key_in_menus()
    }

    /// Window closing: refused if Alt+F4 is held and `quitShortcuts` disabled.
    pub(crate) fn quit_allowed(&self) -> bool {
        self.options.b("quitShortcuts") || !(self.mods.alt_key() && self.binds.phys.contains(&KeyCode::F4))
    }

    /// The window has the keyboard.
    pub(crate) fn window_focused(&self) -> bool {
        self.binds.focused
    }

    /// Mouse captured or released (screen open): state of the actions (§ 1.3).
    pub(crate) fn keys_grab(&mut self, on: bool) {
        if on {
            self.binds.resume();
        } else {
            self.binds.release_all();
            self.act.forget_presses();
        }
        self.sync_act_buttons();
    }

    /// Attack, use and pick-block buttons according to the state of the actions.
    fn sync_act_buttons(&mut self) {
        for (b, i) in [ATTACK, USE, PICK].into_iter().enumerate() {
            if !self.binds.down(i) {
                self.act.release(b);
            }
        }
    }

    /// Keyboard key in game (no screen, input closed): Esc, then the actions.
    pub(crate) fn game_keyboard(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(k) = event.physical_key else { return };
        let pressed = event.state == ElementState::Pressed;
        if pressed && k == KeyCode::Escape && !event.repeat {
            // Esc with no screen: pause menu (§ 2.1), no packet sent.
            self.escape_to_pause();
            return;
        }
        // Free debug camera (specific to Rustcraft): only with RUSTCRAFT_FREECAM=1.
        if pressed && k == KeyCode::F7 && !event.repeat && rc_data::env_flag!("RUSTCRAFT_FREECAM") {
            self.free_cam = !self.free_cam;
        }
        if pressed {
            self.keys.insert(k);
        } else {
            self.keys.remove(&k);
        }
        self.game_input(Input::Key(k), pressed);
    }

    /// Mouse button in game (mouse captured).
    pub(crate) fn game_mouse(&mut self, state: ElementState, button: MouseButton) {
        if let Some(b) = mouse_index(button) {
            self.game_input(Input::Mouse(b), state == ElementState::Pressed);
        }
    }

    /// Press (repeats included) or release of an input in game: all the assigned actions
    /// change state; a press triggers each one.
    fn game_input(&mut self, inp: Input, pressed: bool) {
        let mut hit = [false; N];
        for i in self.binds.matching(inp) {
            hit[i] = true;
        }
        for (i, &h) in hit.iter().enumerate() {
            if !h {
                continue;
            }
            self.binds.set_down(i, pressed);
            if pressed {
                self.game_action(i);
            }
        }
        self.sync_act_buttons();
    }

    /// An action triggered by its key (§ 2).
    fn game_action(&mut self, i: usize) {
        match i {
            ATTACK | USE | PICK => {
                let b = [ATTACK, USE, PICK].iter().position(|&x| x == i).unwrap_or(0);
                if self.grabbed {
                    self.act.press(b);
                }
            }
            DROP if self.grabbed => self.act.drop_key(self.mods.control_key()),
            SWAP if self.grabbed => self.act.swap_key(),
            TOGGLE_GUI => self.hud.hidden = !self.hud.hidden,
            INVENTORY if self.env.game_mode != 3 => {
                // Vehicle with inventory: screen requested from the server (`mounts.md` § 1.6).
                if self.vehicle_inventory() || self.ride_inventory() {
                    return;
                }
                // Inventory: local opening, no packet (§ 3).
                self.open_inventory();
                self.keys.clear();
                self.grab(false);
            }
            CHAT | COMMAND => {
                self.chat.open(if i == COMMAND { "/" } else { "" });
                self.commands_refresh();
                self.cmd.open(&mut self.chat);
                self.commands_send();
                self.keys.clear();
                self.grab(false);
                // Opening a screen releases every held key: an F3 held since before does not turn
                // the letters typed next into F3 + … actions.
                self.debug.modifier_down = false;
            }
            SPECTATOR_SHADER if !self.debug.modifier_down => self.misc.toggle_effect(),
            PERSPECTIVE => self.camera.view = self.camera.view.next(),
            SMOOTH_CAMERA => self.binds.smooth_camera = !self.binds.smooth_camera,
            QUICK_ACTIONS => self.quick_actions(),
            h if (HOTBAR..HOTBAR + 9).contains(&h) => {
                let slot = h - HOTBAR;
                // Spectator: menu keys (`spectator.rs`), otherwise hotbar slot.
                if self.env.game_mode == 3 {
                    self.spectator_hotbar(slot);
                } else if !self.hotbar_activator(slot) {
                    self.hud.selected = slot;
                }
            }
            _ => match opens(i) {
                Some(Opens::Advancements) => {
                    self.open_advancements(false, false);
                    self.debug.modifier_down = false;
                }
                Some(Opens::Social) => self.social_key(),
                Some(Opens::Friends) => self.friends_key(),
                Some(Opens::SpectatorMenu) => self.act.spectator_press(),
                None => {}
            },
        }
    }

    /// Quick actions (G): the tag's dialog if it is alone, otherwise the list of actions.
    fn quick_actions(&mut self) {
        let id = match self.binds.quick_actions.as_slice() {
            [] => return,
            [one] => *one,
            _ => match self.exact.dialogs.iter().position(|(n, _)| n == "minecraft:quick_actions") {
                Some(i) => i as i32,
                None => return,
            },
        };
        self.show_dialog(rc_client::extra::DialogRef::Registry(id), false);
    }

    /// What the key `k` does in a container screen.
    pub(crate) fn screen_key_actions(&self, k: KeyCode) -> ScreenKeys {
        let inp = Input::Key(k);
        ScreenKeys {
            digit: self.binds.screen_swaps(inp).first().copied(),
            drop: self.binds.is(DROP, inp).then_some(self.mods.control_key()),
            pick: self.binds.is(PICK, inp),
            close: k == KeyCode::Escape || self.binds.is(INVENTORY, inp),
        }
    }

    /// Wheel in game (§ 3.6): scaled offsets, accumulation; hotbar or flight speed.
    pub(crate) fn game_scroll(&mut self, delta: MouseScrollDelta) {
        let (x, y) = wheel_offsets(&delta);
        let (wx, wy) = self.hud.wheel(x, y);
        if wx == 0 && wy == 0 {
            return;
        }
        let wheel = if wy == 0 { -wx } else { wy };
        if self.env.game_mode == 3 {
            // Spectator: menu open, next slot; otherwise flight speed (vertical axis only).
            if self.spectator.active() {
                self.spectator.scroll(-wheel);
            } else {
                self.player.fly_speed = Self::spectator_fly_speed(self.player.fly_speed, wy);
            }
            return;
        }
        self.hud.scroll_select(wheel);
    }

    /// Spectator flight speed after `wy` notches: ± 0.005 per notch, between 0 and 0.2.
    pub(crate) fn spectator_fly_speed(speed: f32, wy: i32) -> f32 {
        (speed + wy as f32 * 0.005).clamp(0.0, 0.2)
    }

    /// Raw mouse movement: accumulated, applied at the frame (`mouse_frame`).
    pub(crate) fn mouse_motion(&mut self, dx: f64, dy: f64) {
        if self.grabbed {
            self.binds.turn.0 += dx;
            self.binds.turn.1 += dy;
            self.video.note_input();
        }
    }

    /// Mouse rotation (§ 3.9), once per frame: sensitivity, cinematic camera,
    /// spyglass, inversion; 0.15° per unit.
    pub(crate) fn mouse_frame(&mut self) {
        let now = Instant::now();
        let time = self.binds.last_turn.map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.binds.last_turn = Some(now);
        if let Some(degrees_per_second) = bench_turn() {
            let turn = (degrees_per_second * time) as f32;
            self.yaw += turn;
            self.entities.turn_me(turn, 0.0);
        }
        let (ax, ay) = std::mem::take(&mut self.binds.turn);
        if !self.grabbed || !self.binds.focused {
            return;
        }
        let sens = self.options.mouse_factor();
        let cube = sens / 8.0;
        let (xo, yo) = if self.binds.smooth_camera {
            let (sx, sy) = &mut self.binds.smooth;
            (sx.delta(ax * sens, time * sens), sy.delta(ay * sens, time * sens))
        } else {
            self.binds.smooth = Default::default();
            let k = if self.scoping_first_person() { cube } else { sens };
            (ax * k, ay * k)
        };
        if xo == 0.0 && yo == 0.0 {
            return;
        }
        let xo = if self.options.b("invertXMouse") { -xo } else { xo };
        let yo = if self.options.b("invertYMouse") { -yo } else { yo };
        let (yaw, pitch) = (turn_step(xo), turn_step(yo));
        self.yaw += yaw;
        self.pitch = (self.pitch + pitch).clamp(-90.0, 90.0);
        self.entities.turn_me(yaw, pitch);
        let back = self.clamp_boat_view();
        self.entities.turn_me(back, 0.0);
    }
}

/// Degrees turned for a mouse offset: brought to single precision first, then 0.15 per unit in
/// single precision (the last bits of the angles sent are those of the game).
pub(crate) fn turn_step(offset: f64) -> f32 {
    offset as f32 * 0.15f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wheel offsets as every screen receives them: raw notches (20 pixels per notch), discrete
    /// mode (sign, idle axis at zero, sign of −0 kept), then sensitivity.
    #[test]
    fn wheel_offsets_apply_discrete_mode_and_sensitivity() {
        let set = |discrete, k| WHEEL.with(|c| c.set((discrete, k)));
        set(false, 1.0);
        assert_eq!(wheel_offsets(&MouseScrollDelta::LineDelta(0.0, 2.0)), (0.0, 2.0));
        let px = MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(10.0, -30.0));
        assert_eq!(wheel_offsets(&px), (0.5, -1.5));
        set(false, 0.5);
        assert_eq!(wheel_offsets(&MouseScrollDelta::LineDelta(0.0, 3.0)), (0.0, 1.5));
        set(true, 2.0);
        assert_eq!(wheel_offsets(&px), (2.0, -2.0));
        let (x, y) = wheel_offsets(&MouseScrollDelta::LineDelta(-0.0, 0.25));
        assert_eq!((x.to_bits(), y), ((-0.0f64).to_bits(), 2.0), "idle axis stays a signed zero");
        set(false, 1.0);
    }

    /// Root cause of the wheel gap: no screen converts a wheel delta itself, they all go through
    /// `wheel_offsets` (otherwise discrete mode and sensitivity are skipped there).
    #[test]
    fn wheel_deltas_converted_in_one_place() {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).expect("source folder").flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs")
                    && p.file_name().is_some_and(|n| n != "keys.rs")
                    && std::fs::read_to_string(&p).is_ok_and(|t| t.contains("LineDelta") || t.contains("PixelDelta"))
                {
                    out.push(p.display().to_string());
                }
            }
        }
        let mut found = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert!(found.is_empty(), "local wheel conversions: {found:?}");
    }

    #[test]
    fn indices_match_option_table() {
        for (i, name) in [
            (ATTACK, "key.attack"),
            (USE, "key.use"),
            (FORWARD, "key.forward"),
            (LEFT, "key.left"),
            (BACK, "key.back"),
            (RIGHT, "key.right"),
            (JUMP, "key.jump"),
            (SNEAK, "key.sneak"),
            (SPRINT, "key.sprint"),
            (DROP, "key.drop"),
            (INVENTORY, "key.inventory"),
            (CHAT, "key.chat"),
            (PLAYERLIST, "key.playerlist"),
            (PICK, "key.pickItem"),
            (COMMAND, "key.command"),
            (FRIENDS, "key.friends"),
            (SOCIAL, "key.otherPlayers"),
            (TOGGLE_GUI, "key.toggleGui"),
            (SPECTATOR_SHADER, "key.toggleSpectatorShaderEffects"),
            (SCREENSHOT, "key.screenshot"),
            (PERSPECTIVE, "key.togglePerspective"),
            (SMOOTH_CAMERA, "key.smoothCamera"),
            (FULLSCREEN, "key.fullscreen"),
            (SPECTATOR_OUTLINES, "key.spectatorOutlines"),
            (SPECTATOR_HOTBAR, "key.spectatorHotbar"),
            (SWAP, "key.swapOffhand"),
            (REPEAT_RECIPE, "key.repeatRecipeOrTrade"),
            (SAVE_TOOLBAR, "key.saveToolbarActivator"),
            (LOAD_TOOLBAR, "key.loadToolbarActivator"),
            (ADVANCEMENTS, "key.advancements"),
            (QUICK_ACTIONS, "key.quickActions"),
            (DEBUG_OVERLAY, "key.debug.overlay"),
            (DEBUG_MODIFIER, "key.debug.modifier"),
            (HOTBAR, "key.hotbar.1"),
            (N - 1, "key.hotbar.9"),
        ] {
            assert_eq!(KEYS[i].0, name);
        }
    }

    #[test]
    fn names_round_trip() {
        for &k in crate::keynames::CODES {
            assert_eq!(parse(crate::keynames::key_name(k)), Some(Input::Key(k)), "{k:?}");
        }
        assert_eq!(parse("key.mouse.left"), Some(Input::Mouse(0)));
        assert_eq!(parse("key.mouse.4"), Some(Input::Mouse(3)));
        assert_eq!(parse(&crate::options::mouse_name(5)), Some(Input::Mouse(5)));
        assert_eq!(parse("key.keyboard.unknown"), None);
    }

    fn binds(extra: &str) -> Binds {
        let mut b = Binds::default();
        b.sync(&Options::parse(extra));
        b
    }

    #[test]
    fn rebinding_conflicts_and_toggles() {
        let b = binds("key_key.forward:key.keyboard.up\nkey_key.jump:key.keyboard.w");
        assert!(b.is(FORWARD, Input::Key(KeyCode::ArrowUp)));
        assert!(!b.is(FORWARD, Input::Key(KeyCode::KeyW)));
        // W: jump alone; two actions on the same key both act.
        let b = binds("key_key.drop:key.keyboard.f");
        let both: Vec<_> = b.matching(Input::Key(KeyCode::KeyF)).collect();
        assert_eq!(both, vec![DROP, SWAP]);
        let mut b = binds("toggleCrouch:true\nkey_key.attack:key.mouse.5");
        assert!(b.is(ATTACK, Input::Mouse(4)));
        b.set_down(SNEAK, true);
        b.set_down(SNEAK, false);
        assert!(b.down(SNEAK), "toggle: the release changes nothing");
        // Screen opened then closed: the toggle comes back, a simple key follows the keyboard.
        b.release_all();
        assert!(!b.down(SNEAK));
        b.phys.insert(KeyCode::KeyW);
        b.resume();
        assert!(b.down(SNEAK) && b.down(FORWARD) && !b.down(JUMP));
        b.set_down(SNEAK, true);
        assert!(!b.down(SNEAK));
    }

    #[test]
    fn smooth_camera_eases_and_settles() {
        let mut s = Smooth::default();
        let first = s.delta(10.0, 0.016);
        let mut total = first;
        for _ in 0..400 {
            total += s.delta(0.0, 0.016);
        }
        assert!(first < 10.0 * 0.016, "damped start {first}");
        assert!((total - 10.0).abs() < 0.5, "almost reaches the target {total}");
    }

    /// Target exactly reached with a negative inertia left: the sign of 0 is 0, so no motion
    /// (Rust's sign of 0.0 would be 1 and replay the inertia).
    #[test]
    fn smooth_camera_stays_put_on_an_exact_zero() {
        let mut s = Smooth { target: 0.0, remaining: 0.0, last: -1.0 };
        assert_eq!(s.delta(0.0, 1.0).to_bits(), 0.0f64.to_bits());
        assert_eq!((s.last, s.remaining), (-0.5, 0.0));
        let mut s = Smooth { target: 0.0, remaining: 0.0, last: 1.0 };
        assert_eq!(s.delta(-0.0, 1.0), 0.0);
        assert_eq!(s.remaining, 0.0);
    }
}
