//! In-game menu screens (`docs/specs/option-menus.md` § 2–3): pause menu, Options screen and
//! sub-screens (graphics, sounds, controls, mouse, keys, chat, accessibility, language,
//! skin). Each screen carries a [`Panel`] rebuilt when the interface size changes;
//! the options are read and written in [`Options`].

use std::time::Instant;

use rc_text::StyledChar;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::gui::Gui;
use crate::options::{self, Cat, KEYS, Options, Ty, Val, java_double};
use crate::tech_blocks::java_fixed;
use crate::widgets::{self, Entry, Event, Kind, List, Panel, TextField, Widget, chars, tr};

mod narration;

/// Request from the screen to the application.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Return to the game (mouse recaptured).
    Resume,
    /// Disconnection (closing on the client side).
    Disconnect,
    /// Settings changed: effects to apply.
    Changed,
    /// Volume slider moved: category, new value (sound preview outside the world).
    SoundPreview(rc_audio::Category, f32),
    /// Writing of `options.txt` (and client information if changed).
    Save,
    /// Language chosen (code): translations to reload.
    Language(String),
    /// "Resource Packs" screen (`pack_screen.rs`).
    ResourcePacks,
    /// "High Contrast" switched (new value): its built-in pack added or removed.
    HighContrast(bool),
    /// Advancements and statistics screens, opened on top of the pause menu (keyboard).
    Advancements(bool),
    Stats(bool),
    /// World options (`world_options.rs`): difficulty, lock, personal mode (singleplayer).
    ChangeDifficulty(i32),
    LockDifficulty,
    /// Game rules: request for the values, then sending of the modified rules.
    RequestGameRules,
    SetGameRules(Vec<(String, String)>),
    /// Button added by the server to the pause menu (dialog).
    PauseExtra,
    /// Credits scroll ("Credits & Attributions").
    Credits,
    /// Link confirmed: opened in the browser.
    OpenUrl(String),
    /// Player hidden (true) or shown again in the chat: name (chat message).
    HidePlayer(bool, String),
    /// World options changed (singleplayer): rights, modes, local network.
    ChangeWorld(rc_sim::lan::rights::WorldOptions),
    /// Narrator option changed: said, and shown in a notification.
    Narrator,
    /// Text to say at once.
    Say(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Id {
    Pause,
    /// Game paused without its menu (F3 held with Escape): the title alone over the game.
    Paused,
    Options,
    Video,
    Sounds,
    Controls,
    Mouse,
    Keybinds,
    Chat,
    Accessibility,
    Language,
    Skin,
    /// Screens of `world_options.rs`.
    WorldOptions,
    GameRules,
    Restrictions,
    Credits,
    /// Other players of the server or of the world open to the LAN, then the options of one of them.
    Social,
    PlayerOptions,
    /// Friends list of the Microsoft account, read only.
    Friends,
    Confirm(Confirm),
    /// Generic sub-screens: online, font.
    Online,
    Font,
}

/// Confirmations (`world_options.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Confirm {
    /// Locking of the difficulty (window over the world options).
    LockDifficulty,
    /// Abandoning the modified game rules.
    DiscardRules,
    /// Opening of a link (`World::url`).
    Link,
    /// Welcome of the demo (`World::demo_keys`).
    DemoIntro,
}

impl Id {
    /// Screens to stack on the pause menu for the demonstration (`RUSTCRAFT_MENUTEST`).
    pub fn test_path(name: &str) -> Option<Vec<Id>> {
        Some(match name {
            "pause" => Vec::new(),
            "world_options" => vec![Id::WorldOptions],
            "game_rules" => vec![Id::WorldOptions, Id::GameRules],
            "restrictions" => vec![Id::WorldOptions, Id::Restrictions],
            "online" => vec![Id::Options, Id::Online],
            "font" => vec![Id::Options, Id::Language, Id::Font],
            "credits" => vec![Id::Options, Id::Credits],
            "social" => vec![Id::Social],
            "friends" => vec![Id::Friends],
            "player_options" => vec![Id::Social, Id::PlayerOptions],
            "options" => vec![Id::Options],
            "video" => vec![Id::Options, Id::Video],
            "sounds" => vec![Id::Options, Id::Sounds],
            "controls" => vec![Id::Options, Id::Controls],
            "mouse" => vec![Id::Options, Id::Controls, Id::Mouse],
            "keybinds" => vec![Id::Options, Id::Controls, Id::Keybinds],
            "chat" => vec![Id::Options, Id::Chat],
            "accessibility" => vec![Id::Options, Id::Accessibility],
            "language" => vec![Id::Options, Id::Language],
            "skin" => vec![Id::Options, Id::Skin],
            _ => return None,
        })
    }

    fn title(self) -> &'static str {
        match self {
            Id::Pause => "menu.game",
            Id::Paused => "menu.paused",
            Id::Options => "options.title",
            Id::Video => "options.videoTitle",
            Id::Sounds => "options.sounds.title",
            Id::Controls => "controls.title",
            Id::Mouse => "options.mouse_settings.title",
            Id::Keybinds => "controls.keybinds.title",
            Id::Chat => "options.chat.title",
            Id::Accessibility => "options.accessibility.title",
            Id::Language => "options.language.title",
            Id::Skin => "options.skinCustomisation.title",
            Id::Online => "options.online.title",
            Id::Font => "options.font.title",
            id => crate::world_options::title(id).unwrap_or(""),
        }
    }
}

/// Pause screen opened by Escape: without its menu when the debug modifier is held and the game
/// really stops (singleplayer closed to the LAN), the full menu in every other case.
pub(crate) fn pause_screen(debug_modifier: bool, solo: bool, published: bool) -> Id {
    if debug_modifier && solo && !published { Id::Paused } else { Id::Pause }
}

/// Key of the other players: it opens the screen on a server or in a world open to the LAN;
/// otherwise the game only says that it is for multiplayer.
pub(crate) fn social_opens(solo: bool, published: bool) -> bool {
    !solo || published
}

/// Setting displayed by a component.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Opt {
    /// Boolean: cyclic ON / OFF button (true then false).
    Bool(&'static str, &'static str),
    /// Named values: (value in the file, translation key).
    Choice(&'static str, &'static str, &'static [(&'static str, &'static str)]),
    Slider(&'static str, &'static str),
    /// Interface scale: automatic then 1..maximum.
    GuiScale,
    /// Button to a sub-screen.
    Nav(Id, &'static str),
    /// Button to the resource packs screen (`pack_screen.rs`, outside this module).
    Packs(&'static str),
    /// Inactive button (screen or feature absent).
    Off(&'static str),
    /// Inactive setting "name: value".
    OffValue(&'static str, &'static str),
    /// Narrator: what it is allowed to say, inactive without a voice (`narrator.rs`).
    Narrator,
    /// Sound output device (`soundDevice`): default then the devices present.
    Device,
    /// Button to a link (opening confirmation): label, address.
    Link(&'static str, &'static str),
}

/// Row of an option list (§ 3.3).
enum Row {
    Big(Opt),
    Pair(Opt, Option<Opt>),
    Header(&'static str),
}

const HOLD_TOGGLE: &[(&str, &str)] = &[("false", "options.key.hold"), ("true", "options.key.toggle")];

/// "High Contrast" of the accessibility options: a switch that adds or removes the built-in pack of
/// the same name, inactive (with an error tooltip) when that pack is not available.
const HIGH_CONTRAST: &str = "highContrast";
const HIGH_CONTRAST_LABEL: &str = "options.accessibility.high_contrast";

/// The view of a rider turns with its minecart: inactive outside a world with the improved minecarts.
const ROTATE_WITH_MINECART: Opt = Opt::Bool("rotateWithMinecart", "options.rotateWithMinecart");

fn pairs(opts: &[Opt]) -> Vec<Row> {
    opts.chunks(2).map(|c| Row::Pair(c[0], c.get(1).copied())).collect()
}

fn sound_label(c: &str) -> &'static str {
    match c {
        "master" => "soundCategory.master",
        "music" => "soundCategory.music",
        "record" => "soundCategory.record",
        "weather" => "soundCategory.weather",
        "block" => "soundCategory.block",
        "hostile" => "soundCategory.hostile",
        "neutral" => "soundCategory.neutral",
        "player" => "soundCategory.player",
        "ambient" => "soundCategory.ambient",
        "voice" => "soundCategory.voice",
        _ => "soundCategory.ui",
    }
}

const SOUND_KEYS: [&str; 11] = [
    "soundCategory_master",
    "soundCategory_music",
    "soundCategory_record",
    "soundCategory_weather",
    "soundCategory_block",
    "soundCategory_hostile",
    "soundCategory_neutral",
    "soundCategory_player",
    "soundCategory_ambient",
    "soundCategory_voice",
    "soundCategory_ui",
];

/// Contents of the option lists, in the game's order (§ 3.4–3.11).
fn rows(id: Id, opts: &Options) -> Vec<Row> {
    use Opt::*;
    match id {
        Id::Video => {
            let mut r = vec![Row::Header("options.video.display.header")];
            r.push(Row::Big(Slider("fullscreenResolution", "options.fullscreen.exclusive.mode")));
            r.extend(pairs(&[
                Slider("maxFps", "options.framerateLimit"),
                Bool("enableVsync", "options.vsync"),
                Choice(
                    "inactivityFpsLimit",
                    "options.inactivityFpsLimit",
                    &[("minimized", "options.inactivityFpsLimit.minimized"), ("afk", "options.inactivityFpsLimit.afk")],
                ),
                GuiScale,
                Bool("fullscreen", "options.fullscreen"),
                Bool("exclusiveFullscreen", "options.exclusiveFullscreen"),
                Slider("gamma", "options.gamma"),
                Choice(
                    "preferredGraphicsBackend",
                    "options.graphicsApi",
                    &[
                        ("default", "options.graphicsApi.default"),
                        ("opengl", "options.graphicsApi.opengl"),
                        ("vulkan", "options.graphicsApi.vulkanNonExperimental"),
                    ],
                ),
            ]));
            r.push(Row::Header("options.video.quality.header"));
            r.push(Row::Big(Slider("graphicsPreset", "options.graphics.preset")));
            r.extend(pairs(&[
                Slider("biomeBlendRadius", "options.biomeBlendRadius"),
                Slider("renderDistance", "options.renderDistance"),
                Choice(
                    "prioritizeChunkUpdates",
                    "options.prioritizeChunkUpdates",
                    &[
                        ("0", "options.prioritizeChunkUpdates.none"),
                        ("1", "options.prioritizeChunkUpdates.byPlayer"),
                        ("2", "options.prioritizeChunkUpdates.nearby"),
                    ],
                ),
                Slider("simulationDistance", "options.simulationDistance"),
                Bool("ao", "options.ao"),
                Choice(
                    "renderClouds",
                    "options.renderClouds",
                    &[("false", "options.off"), ("fast", "options.clouds.fast"), ("true", "options.clouds.fancy")],
                ),
                Choice(
                    "particles",
                    "options.particles",
                    &[
                        ("0", "options.particles.all"),
                        ("1", "options.particles.decreased"),
                        ("2", "options.particles.minimal"),
                    ],
                ),
                Slider("mipmapLevels", "options.mipmapLevels"),
                Bool("entityShadows", "options.entityShadows"),
                Slider("entityDistanceScaling", "options.entityDistanceScaling"),
                Slider("menuBackgroundBlurriness", "options.accessibility.menu_background_blurriness"),
                Slider("cloudRange", "options.renderCloudsDistance"),
                Bool("cutoutLeaves", "options.cutoutLeaves"),
                Slider("weatherRadius", "options.weatherRadius"),
                Choice(
                    "textureFiltering",
                    "options.textureFiltering",
                    &[
                        ("0", "options.textureFiltering.none"),
                        ("1", "options.textureFiltering.rgss"),
                        ("2", "options.textureFiltering.anisotropic"),
                    ],
                ),
                // Inactive (value still shown) unless the filtering is anisotropic.
                Slider(MAX_ANISOTROPY, "options.maxAnisotropy"),
                Bool("improvedFog", "options.improvedFog"),
                Bool(IMPROVED_TRANSPARENCY, "options.improvedTransparency"),
            ]));
            r.push(Row::Header("options.video.preferences.header"));
            r.extend(pairs(&[
                Bool("showAutosaveIndicator", "options.autosaveIndicator"),
                Bool("vignette", "options.vignette"),
                Choice(
                    "attackIndicator",
                    "options.attackIndicator",
                    &[("0", "options.off"), ("1", "options.attack.crosshair"), ("2", "options.attack.hotbar")],
                ),
                Slider("chunkSectionFadeInTime", "options.chunkFade"),
            ]));
            r
        }
        Id::Sounds => {
            let mut r = vec![Row::Big(Slider(SOUND_KEYS[0], sound_label("master")))];
            let others: Vec<Opt> = SOUND_KEYS[1..]
                .iter()
                .map(|k| Slider(k, sound_label(k.trim_start_matches("soundCategory_"))))
                .collect();
            r.extend(pairs(&others));
            r.push(Row::Big(Device));
            r.extend(pairs(&[
                Bool("showSubtitles", "options.showSubtitles"),
                Bool(DIRECTIONAL_AUDIO, "options.directionalAudio"),
                Choice(
                    "musicFrequency",
                    "options.music_frequency",
                    &[
                        ("DEFAULT", "options.music_frequency.default"),
                        ("FREQUENT", "options.music_frequency.frequent"),
                        ("CONSTANT", "options.music_frequency.constant"),
                    ],
                ),
                Choice(
                    "musicToast",
                    "options.musicToast",
                    &[
                        ("never", "options.musicToast.never"),
                        ("pause", "options.musicToast.pauseMenu"),
                        ("pause_and_toast", "options.musicToast.pauseMenuAndToast"),
                    ],
                ),
            ]));
            r
        }
        Id::Chat => pairs(&[
            Choice(
                "chatVisibility",
                "options.chat.visibility",
                &[
                    ("0", "options.chat.visibility.full"),
                    ("1", "options.chat.visibility.system"),
                    ("2", "options.chat.visibility.hidden"),
                ],
            ),
            Bool("chatColors", "options.chat.color"),
            Bool("chatLinks", "options.chat.links"),
            Bool("chatLinksPrompt", "options.chat.links.prompt"),
            Slider("chatOpacity", "options.chat.opacity"),
            Slider("textBackgroundOpacity", "options.accessibility.text_background_opacity"),
            Slider("chatScale", "options.chat.scale"),
            Slider("chatLineSpacing", "options.chat.line_spacing"),
            Slider("chatDelay", "options.chat.delay_instant"),
            Slider("chatWidth", "options.chat.width"),
            Slider("chatHeightFocused", "options.chat.height.focused"),
            Slider("chatHeightUnfocused", "options.chat.height.unfocused"),
            Narrator,
            Bool("autoSuggestions", "options.autoSuggestCommands"),
            Bool("hideMatchedNames", "options.hideMatchedNames"),
            Bool("reducedDebugInfo", "options.reducedDebugInfo"),
            Bool("onlyShowSecureChat", "options.onlyShowSecureChat"),
            Bool("saveChatDrafts", "options.chat.drafts"),
        ]),
        Id::Accessibility => {
            let mut r = vec![Row::Pair(Narrator, Some(Nav(Id::Controls, "options.controls")))];
            r.extend(pairs(&[
                Bool("showSubtitles", "options.showSubtitles"),
                Bool(HIGH_CONTRAST, HIGH_CONTRAST_LABEL),
                Slider("menuBackgroundBlurriness", "options.accessibility.menu_background_blurriness"),
                Slider("textBackgroundOpacity", "options.accessibility.text_background_opacity"),
                Choice(
                    "backgroundForChatOnly",
                    "options.accessibility.text_background",
                    &[
                        ("true", "options.accessibility.text_background.chat"),
                        ("false", "options.accessibility.text_background.everywhere"),
                    ],
                ),
                Slider("chatOpacity", "options.chat.opacity"),
                Slider("chatLineSpacing", "options.chat.line_spacing"),
                Slider("chatDelay", "options.chat.delay_instant"),
                Slider("notificationDisplayTime", "options.notifications.display_time"),
                Bool("bobView", "options.viewBobbing"),
                Slider("screenEffectScale", "options.screenEffectScale"),
                Slider("fovEffectScale", "options.fovEffectScale"),
                Slider("darknessEffectScale", "options.darknessEffectScale"),
                Slider("damageTiltStrength", "options.damageTiltStrength"),
                Slider("glintSpeed", "options.glintSpeed"),
                Slider("glintStrength", "options.glintStrength"),
                Bool("hideLightningFlashes", "options.hideLightningFlashes"),
                Bool("darkMojangStudiosBackground", "options.darkMojangStudiosBackgroundColor"),
                Slider("panoramaScrollSpeed", "options.accessibility.panorama_speed"),
                Bool("hideSplashTexts", "options.hideSplashTexts"),
                Bool("narratorHotkey", "options.accessibility.narrator_hotkey"),
                ROTATE_WITH_MINECART,
                Bool("highContrastBlockOutline", "options.accessibility.high_contrast_block_outline"),
            ]));
            r
        }
        Id::Controls => {
            let mut r =
                vec![Row::Pair(Nav(Id::Mouse, "options.mouse_settings"), Some(Nav(Id::Keybinds, "controls.keybinds")))];
            r.extend(pairs(&[
                Choice("toggleCrouch", "key.sneak", HOLD_TOGGLE),
                Choice("toggleSprint", "key.sprint", HOLD_TOGGLE),
                Choice("toggleAttack", "key.attack", HOLD_TOGGLE),
                Choice("toggleUse", "key.use", HOLD_TOGGLE),
                Bool("autoJump", "options.autoJump"),
                Slider("sprintWindow", "options.sprintWindow"),
                Bool("quitShortcuts", "options.quitShortcuts"),
                Bool("operatorItemsTab", "options.operatorItemsTab"),
            ]));
            r
        }
        Id::Mouse => pairs(&[
            Slider("mouseSensitivity", "options.sensitivity"),
            Slider("mouseWheelSensitivity", "options.mouseWheelSensitivity"),
            Bool("discrete_mouse_scroll", "options.discrete_mouse_scroll"),
            Bool("invertXMouse", "options.invertMouseX"),
            Bool("invertYMouse", "options.invertMouseY"),
            Bool("allowCursorChanges", "options.allowCursorChanges"),
        ]),
        Id::Skin => pairs(&[
            Bool("modelPart_cape", "options.modelPart.cape"),
            Bool("modelPart_jacket", "options.modelPart.jacket"),
            Bool("modelPart_left_sleeve", "options.modelPart.left_sleeve"),
            Bool("modelPart_right_sleeve", "options.modelPart.right_sleeve"),
            Bool("modelPart_left_pants_leg", "options.modelPart.left_pants_leg"),
            Bool("modelPart_right_pants_leg", "options.modelPart.right_pants_leg"),
            Bool("modelPart_hat", "options.modelPart.hat"),
            Choice(
                "mainHand",
                "options.mainHand",
                &[("left", "options.mainHand.left"), ("right", "options.mainHand.right")],
            ),
        ]),
        // Friends: what the account says, never changed from here.
        Id::Online => {
            use rc_client::session::flag;
            let account = |f| {
                let on = rc_client::session::account_read() && rc_client::session::user_properties().flag(f);
                if on { "options.on" } else { "options.off" }
            };
            let notif = if opts.b("inGameNotification") { "options.on" } else { "options.off" };
            vec![
                Row::Header("options.online.friends.header"),
                Row::Pair(
                    OffValue("options.friendsList", account(flag::FRIENDS_ENABLED)),
                    Some(OffValue("options.allowFriendRequests", account(flag::ACCEPT_FRIEND_INVITES))),
                ),
                Row::Pair(
                    OffValue("options.inGameNotification", notif),
                    Some(Link("options.online.xboxSettings", crate::world_options::PRIVACY_URL)),
                ),
                Row::Header("options.online.servers.header"),
                Row::Big(Bool("allowServerListing", "options.allowServerListing")),
                Row::Header("options.online.realms.header"),
                Row::Big(Bool("realmsNotifications", "options.realmsNotifications.button")),
            ]
        }
        Id::Font => pairs(&[
            Bool("forceUnicodeFont", "options.forceUnicodeFont"),
            Bool("japaneseGlyphVariants", "options.japaneseGlyphVariants"),
        ]),
        _ => Vec::new(),
    }
}

// ---------- Sliders: position ↔ value (§ 3.1) ----------

#[derive(Debug, Clone, Copy)]
enum Sk {
    /// Integer `[lo, hi]`.
    Int(i32, i32),
    /// Integer `k × mul`, `k ∈ [lo, hi]`.
    Mul(i32, i32, i32),
    /// Real `k / div`, `k ∈ [lo, hi]`.
    Div(i32, i32, f64),
    Unit,
    /// Field of view: integer 30–110 stored as `(fov − 70) / 40`.
    Fov,
    /// Value = square of the position.
    Square,
    /// Wheel: `10^(n / 100)`, `n ∈ [−200, 100]`, not discrete.
    Wheel,
    /// Exclusive fullscreen mode: −1 (current mode) then the screen's modes (`video.rs`).
    Modes,
    /// Graphics preset (4-step enumeration).
    Preset,
}

fn slider_kind(key: &str) -> Sk {
    match key {
        "biomeBlendRadius" => Sk::Int(0, 7),
        "renderDistance" => Sk::Int(2, 32),
        "simulationDistance" => Sk::Int(5, 32),
        "maxFps" => Sk::Mul(1, 26, 10),
        "mipmapLevels" => Sk::Int(0, 4),
        "entityDistanceScaling" => Sk::Div(2, 20, 4.0),
        "menuBackgroundBlurriness" => Sk::Int(0, 10),
        "cloudRange" => Sk::Int(2, 128),
        "maxAnisotropyBit" => Sk::Int(1, 3),
        "weatherRadius" => Sk::Int(3, 10),
        "chunkSectionFadeInTime" => Sk::Div(0, 40, 20.0),
        "chatDelay" => Sk::Div(0, 60, 10.0),
        "notificationDisplayTime" => Sk::Div(5, 100, 10.0),
        "sprintWindow" => Sk::Int(0, 10),
        "fov" => Sk::Fov,
        "fovEffectScale" | "darknessEffectScale" => Sk::Square,
        "mouseWheelSensitivity" => Sk::Wheel,
        "graphicsPreset" => Sk::Preset,
        "fullscreenResolution" => Sk::Modes,
        _ => Sk::Unit,
    }
}

/// Integer bounds of a discrete slider (or of the wheel).
fn int_range(k: Sk) -> Option<(i32, i32)> {
    match k {
        Sk::Int(lo, hi) | Sk::Mul(lo, hi, _) | Sk::Div(lo, hi, _) => Some((lo, hi)),
        Sk::Fov => Some((30, 110)),
        Sk::Wheel => Some((-200, 100)),
        Sk::Preset => Some((0, 3)),
        Sk::Modes => Some((-1, crate::video::mode_count() - 1)),
        Sk::Unit | Sk::Square => None,
    }
}

fn int_pos(k: i32, lo: i32, hi: i32) -> f64 {
    if k <= lo {
        0.0
    } else if k >= hi {
        1.0
    } else {
        (f64::from(k - lo) + 0.5) / f64::from(hi + 1 - lo)
    }
}

fn pos_int(v: f64, lo: i32, hi: i32) -> i32 {
    let v = v.clamp(0.0, 0.99999);
    lo + (v * f64::from(hi + 1 - lo)).floor() as i32
}

const PRESET_NAMES: [&str; 4] = ["fast", "fancy", "fabulous", "custom"];

/// Current integer index of a discrete slider.
fn current_int(key: &str, o: &Options, k: Sk) -> i32 {
    match k {
        Sk::Int(..) => o.i(key),
        Sk::Mul(_, _, m) => o.i(key) / m,
        Sk::Div(_, _, d) => (o.f(key) * d) as i32,
        Sk::Fov => o.fov(),
        Sk::Wheel => crate::options::wheel_step(o.f(key)),
        Sk::Preset => PRESET_NAMES.iter().position(|p| *p == o.s(key)).unwrap_or(1) as i32,
        Sk::Modes => crate::video::mode_index(o.s(key)),
        Sk::Unit | Sk::Square => 0,
    }
}

/// Option value from an integer index.
fn int_value(k: Sk, n: i32) -> Val {
    match k {
        Sk::Int(..) => Val::I(n),
        Sk::Mul(_, _, m) => Val::I(n * m),
        Sk::Div(_, _, d) => Val::F(f64::from(n) / d),
        Sk::Fov => Val::F(f64::from(n - 70) / 40.0),
        Sk::Wheel => Val::F(10f64.powf(f64::from(n) / 100.0)),
        Sk::Preset => Val::S(PRESET_NAMES[n.clamp(0, 3) as usize].into()),
        Sk::Modes => Val::S(crate::video::mode_json(n)),
        Sk::Unit | Sk::Square => Val::I(n),
    }
}

/// Slider position for the current value.
fn slider_pos(key: &str, o: &Options) -> f64 {
    let k = slider_kind(key);
    match k {
        Sk::Unit => o.f(key),
        Sk::Square => o.f(key).sqrt(),
        Sk::Preset => f64::from(current_int(key, o, k)) / 3.0,
        _ => {
            let (lo, hi) = int_range(k).unwrap_or((0, 1));
            int_pos(current_int(key, o, k), lo, hi)
        }
    }
}

/// Option value from a slider position.
fn pos_value(key: &str, v: f64) -> Val {
    let k = slider_kind(key);
    match k {
        Sk::Unit => Val::F(v),
        Sk::Square => Val::F(v * v),
        Sk::Preset => int_value(k, ((v * 4.0).floor() as i32).clamp(0, 3)),
        _ => {
            let (lo, hi) = int_range(k).unwrap_or((0, 1));
            int_value(k, pos_int(v, lo, hi))
        }
    }
}

/// Steps of a slider for the keyboard (0 = continuous).
fn slider_steps(key: &str) -> u32 {
    match slider_kind(key) {
        Sk::Unit | Sk::Square | Sk::Wheel => 0,
        k => int_range(k).map_or(0, |(lo, hi)| (hi - lo + 1) as u32),
    }
}

/// Sliders applied 600 ms after the last movement (§ 1.5).
fn deferred(key: &str) -> bool {
    matches!(key, "renderDistance" | "simulationDistance" | "biomeBlendRadius")
}

// ---------- Labels ----------

fn val_text(v: &Val) -> String {
    match v {
        Val::B(b) => b.to_string(),
        Val::I(i) => i.to_string(),
        Val::F(f) => java_double(*f),
        Val::S(s) => s.clone(),
        Val::L(_) => String::new(),
    }
}

/// Label of a slider for a value (§ 3.1, 3.4–3.9).
fn slider_label(lang: &rc_text::Lang, key: &str, name: &str, v: &Val) -> String {
    let t = |k: &str, a: &[String]| tr(lang, k, a);
    let n = t(name, &[]);
    let gv = |value: String| t("options.generic_value", &[n.clone(), value]);
    let pct = |f: f64| t("options.percent_value", &[n.clone(), ((f * 100.0).floor() as i64).to_string()]);
    let off = || gv(t("options.off", &[]));
    // Name and OFF in one key (differs from `off()` in some languages).
    let off_composed = || t("options.off.composed", std::slice::from_ref(&n));
    let (i, f) = match v {
        Val::I(i) => (*i, f64::from(*i)),
        Val::F(f) => (*f as i32, *f),
        _ => (0, 0.0),
    };
    match key {
        "fullscreenResolution" if crate::video::mode_count() == 0 => t("options.fullscreen.unavailable", &[]),
        "fullscreenResolution" => match crate::video::mode_label_args(&val_text(v)) {
            Some(a) => gv(t("options.fullscreen.entry", &a)),
            None => gv(t("options.fullscreen.current", &[])),
        },
        "renderDistance" | "simulationDistance" | "cloudRange" => gv(t("options.chunks", &[i.to_string()])),
        "biomeBlendRadius" => gv(t(&format!("options.biomeBlendRadius.{}", 2 * i + 1), &[])),
        "maxFps" if i >= 260 => gv(t("options.framerateLimit.max", &[])),
        "maxFps" => gv(t("options.framerate", &[i.to_string()])),
        "mipmapLevels" if i == 0 => off_composed(),
        "menuBackgroundBlurriness" | "sprintWindow" if i == 0 => off(),
        "sprintWindow" => gv(t("options.value", &[i.to_string()])),
        "mipmapLevels" | "menuBackgroundBlurriness" => gv(i.to_string()),
        "maxAnisotropyBit" => gv(t("options.multiplier", &[(1 << i).to_string()])),
        "weatherRadius" => gv(t("options.blocks", &[i.to_string()])),
        "entityDistanceScaling" => pct(f),
        // Fixed decimals rounded like Java's formatter (half up on the shortest digits).
        "chunkSectionFadeInTime" if f <= 0.0 => t("options.chunkFade.none", &[]),
        "chunkSectionFadeInTime" => t("options.chunkFade.seconds", &[java_fixed(f, 2)]),
        "chatDelay" if f <= 0.0 => t("options.chat.delay_none", &[]),
        "chatDelay" => t("options.chat.delay", &[java_fixed(f, 1)]),
        "notificationDisplayTime" => gv(t("options.multiplier", &[java_double(f)])),
        // Truncated percentage, shown without a percent sign.
        "gamma" => match (f * 100.0) as i32 {
            0 => gv(t("options.gamma.min", &[])),
            50 => gv(t("options.gamma.default", &[])),
            100 => gv(t("options.gamma.max", &[])),
            g => gv(g.to_string()),
        },
        "fov" => match options::fov_degrees(f) {
            70 => gv(t("options.fov.min", &[])),
            110 => gv(t("options.fov.max", &[])),
            d => gv(d.to_string()),
        },
        "mouseSensitivity" if f == 0.0 => gv(t("options.sensitivity.min", &[])),
        "mouseSensitivity" if f == 1.0 => gv(t("options.sensitivity.max", &[])),
        "mouseSensitivity" => pct(2.0 * f),
        "mouseWheelSensitivity" => gv(java_fixed(f, 2)),
        "chatOpacity" => pct(f * 0.9 + 0.1),
        "chatWidth" => t("options.pixel_value", &[n.clone(), ((f * 280.0 + 40.0).floor() as i32).to_string()]),
        "chatHeightFocused" | "chatHeightUnfocused" => {
            t("options.pixel_value", &[n.clone(), ((f * 160.0 + 20.0).floor() as i32).to_string()])
        }
        "graphicsPreset" => gv(t(&format!("options.graphics.{}", val_text(v)), &[])),
        "chatScale" if f == 0.0 => off_composed(),
        k if (k.starts_with("soundCategory_")
            || matches!(
                k,
                "screenEffectScale"
                    | "fovEffectScale"
                    | "darknessEffectScale"
                    | "glintSpeed"
                    | "glintStrength"
                    | "damageTiltStrength"
            ))
            && f == 0.0 =>
        {
            off()
        }
        _ => pct(f),
    }
}

/// Label of an option component.
fn opt_label(lang: &rc_text::Lang, o: &Options, opt: &Opt, pending: Option<&Val>, max_scale: u32) -> String {
    let t = |k: &str, a: &[String]| tr(lang, k, a);
    let gv = |name: &str, value: String| t("options.generic_value", &[t(name, &[]), value]);
    match *opt {
        Opt::Bool(key, name) => gv(name, t(if o.b(key) { "options.on" } else { "options.off" }, &[])),
        Opt::Choice(key, name, values) => {
            let cur = match o.ty(key) {
                Some(Ty::Bool) => o.b(key).to_string(),
                Some(Ty::Int(..)) => o.i(key).to_string(),
                _ => o.s(key).to_owned(),
            };
            let label = values.iter().find(|v| v.0 == cur).map_or_else(|| cur.clone(), |v| t(v.1, &[]));
            gv(name, label)
        }
        Opt::Slider(key, name) => {
            let v = pending.cloned().unwrap_or_else(|| match o.ty(key) {
                // Written from the handle, itself placed on a step of the value kept.
                _ if matches!(slider_kind(key), Sk::Wheel) => pos_value(key, slider_pos(key, o)),
                Some(Ty::Int(..)) => Val::I(o.i(key)),
                Some(Ty::Enum(_) | Ty::RawStr) => Val::S(o.s(key).to_owned()),
                _ => Val::F(o.f(key)),
            });
            slider_label(lang, key, name, &v)
        }
        Opt::GuiScale => {
            let s = o.i("guiScale");
            let v = if s == 0 || s as u32 > max_scale { t("options.guiScale.auto", &[]) } else { s.to_string() };
            gv("options.guiScale", v)
        }
        Opt::Nav(_, name) | Opt::Packs(name) | Opt::Off(name) | Opt::Link(name, _) => t(name, &[]),
        Opt::OffValue(name, value) => gv(name, t(value, &[])),
        Opt::Narrator => narrator_label(lang, o, true),
        Opt::Device => match o.s("soundDevice") {
            "" => gv("options.audioDevice", t("options.audioDevice.default", &[])),
            d => gv("options.audioDevice", d.strip_prefix("OpenAL Soft on ").unwrap_or(d).to_owned()),
        },
    }
}

// ---------- Screens ----------

/// Identifiers: option components = 100 + rank; keys = 1000 + i (assignment),
/// 2000 + i (reset).
const OPT_BASE: u32 = 100;
const BIND: u32 = 1000;
const RESET: u32 = 2000;
/// Titles of the key list, one id per category (the focus is found again by its id).
const CATEGORY: u32 = 900;
const DONE: u32 = 50;
const RESET_ALL: u32 = 51;
const SEARCH: u32 = 52;

const RETURN: u32 = 1;
const ADVANCEMENTS: u32 = 2;
const STATS: u32 = 3;
const REPORT_BUGS: u32 = 4;
const FEEDBACK: u32 = 5;
/// Friends list (also the button of the title screen: `friends_button`).
const FRIENDS: u32 = 6;
const SOCIAL: u32 = 7;
/// Links of the pause menu icons (stable version of the main series: both active).
const BUGS_URL: &str = "https://aka.ms/snapshotbugs?ref=game";
const FEEDBACK_URL: &str = "https://aka.ms/javafeedback?ref=game";
const OPTIONS: u32 = 8;
const WORLD_OPTIONS: u32 = 9;
const DISCONNECT: u32 = 10;
const PAUSE_EXTRA: u32 = 11;
const ONLINE: u32 = 60;
const FONT: u32 = 61;
/// Accessibility guide button (link opening confirmation).
const ACCESSIBILITY_GUIDE: u32 = 62;
const ACCESSIBILITY_URL: &str = "https://aka.ms/MinecraftJavaAccessibility";

struct Screen {
    id: Id,
    panel: Panel,
    title: Vec<StyledChar>,
    /// Interface size at the last layout.
    size: (i32, i32),
    /// Settings of the components (identifier − 100).
    opts: Vec<Opt>,
    /// Deferred sliders: key, value, last movement.
    pending: Vec<(&'static str, Val, Instant)>,
    /// Key awaiting reassignment (index into `KEYS`).
    waiting: Option<usize>,
    /// Codes of the languages displayed, in the order of the list.
    shown: Vec<String>,
    /// Maximum interface scale (cyclic scale button).
    max_scale: u32,
    /// Language screen: code highlighted in the list, kept over rebuilds (resize, return from a
    /// sub-screen). Outer `None`: nothing chosen yet, the saved language is highlighted.
    lang_pick: Option<Option<String>>,
    /// Warning line under the title or above the buttons, with the translation table (its
    /// `generation`) it was built from: rebuilt only when the language changes.
    warning: Option<(u64, Vec<StyledChar>)>,
}

/// Available language: code, name, region.
#[derive(Debug, Clone, PartialEq)]
pub struct Language {
    pub code: String,
    pub name: String,
    pub region: String,
    /// Right-to-left language (reordered text, neutral paragraphs on the right).
    pub bidirectional: bool,
}

/// List of the languages: the `language` section of each `pack.mcmeta` (the game's first, then the
/// packs from the bottom up), a code keeping its first declaration, sorted by code.
pub fn languages_of_stack<'a>(pack_metas: impl IntoIterator<Item = &'a [u8]>) -> Vec<Language> {
    let mut out: Vec<Language> = Vec::new();
    for meta in pack_metas {
        for l in declared_languages(meta) {
            if !out.iter().any(|o| o.code == l.code) {
                out.push(l);
            }
        }
    }
    out.sort_by(|a, b| a.code.cmp(&b.code));
    out
}

/// The `language` section of one `pack.mcmeta`. Like the game, one malformed entry (code of 1 to
/// 16 characters, non-empty name and region, optional boolean direction) makes the whole section
/// declare nothing.
fn declared_languages(pack_mcmeta: &[u8]) -> Vec<Language> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(pack_mcmeta) else { return Vec::new() };
    let Some(section) = v.get("language").and_then(serde_json::Value::as_object) else { return Vec::new() };
    let entry = |(code, l): (&String, &serde_json::Value)| {
        let text = |k: &str| l.get(k)?.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let bidirectional = match l.get("bidirectional") {
            None => false,
            Some(serde_json::Value::Bool(b)) => *b,
            // A number counts as its low byte, like the game's reader.
            Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|f| (f as i64) as i8 != 0),
            Some(_) => return None,
        };
        let code_len = code.encode_utf16().count();
        (1..=16).contains(&code_len).then_some(())?;
        Some(Language { code: code.clone(), name: text("name")?, region: text("region")?, bidirectional })
    };
    section.iter().map(entry).collect::<Option<Vec<_>>>().unwrap_or_default()
}

impl Screen {
    /// Code of the language chosen in the list (language screen only).
    fn chosen_language(&self) -> Option<&String> {
        self.panel.list.as_ref().and_then(|l| l.selected).and_then(|i| self.shown.get(i))
    }
}

/// `Screen::size` of a screen to lay out again as after a resize: no interface has this size.
const OUTDATED: (i32, i32) = (i32::MAX, i32::MAX);

/// Stack of the open menu screens.
#[derive(Default)]
pub struct Menus {
    stack: Vec<Screen>,
    /// Screens a server dialog took the place of: back when it closes.
    aside: Vec<Screen>,
    /// Clicks to sound (`ui.button.click`).
    pub clicks: u32,
    pub languages: Vec<Language>,
    /// Opened outside the world (from the title screen): backgrounds outside the world, over the panorama.
    pub outside: bool,
    /// State of the world options screens, the rules, the social interactions.
    pub world: crate::world_options::World,
    /// Credits scroll over the stack ("Credits & Attributions").
    pub roll: Option<crate::credits_roll::CreditsRoll>,
    /// The built-in high contrast pack is available (the "High Contrast" switch is active).
    pub high_contrast_pack: bool,
    /// The world joined last has the improved minecarts experiment.
    pub improved_minecarts: bool,
    /// The narrator has a voice (its button is active).
    pub voice: bool,
}

impl Menus {
    pub fn new(languages: Vec<Language>) -> Menus {
        Menus { languages, ..Default::default() }
    }

    /// Resources replaced (texts, fonts, `languages`): the screen on top is laid out again as after
    /// a resize; those below are built again when it closes.
    pub fn resources_replaced(&mut self, languages: Vec<Language>) {
        self.languages = languages;
        if let Some(top) = self.stack.last_mut()
            && top.size.0 >= 0
        {
            top.size = OUTDATED;
        }
    }

    /// Game state seen by the world options; a change rebuilds the top screen. The rights lost
    /// close the game rules, and the world options of someone else's server.
    pub fn set_world(&mut self, ctx: crate::world_options::Ctx) {
        if self.world.ctx != ctx {
            let before = std::mem::replace(&mut self.world.ctx, ctx);
            let mut closed = None;
            if self.top() == Some(Id::GameRules) && before.op_level >= 2 && ctx.op_level < 2 {
                closed = self.stack.pop();
            }
            if self.top() == Some(Id::WorldOptions) && self.world.world_options_follow(&before) {
                closed = self.stack.pop();
            }
            match closed {
                Some(s) => self.returned(s.panel.keyboard),
                None => self.rebuild(),
            }
        }
    }

    /// The top screen is built again from what it shows (one already waiting for a whole new layout
    /// still gets it).
    pub(crate) fn rebuild(&mut self) {
        if let Some(top) = self.stack.last_mut().filter(|s| s.size != OUTDATED) {
            top.size = (-2, -2);
        }
    }

    /// The screen over the top one closed, the last input being the keyboard or not: laid out again as
    /// after a resize, without the focus it had when it was left.
    pub(crate) fn returned(&mut self, keyboard: bool) {
        self.world.choose_again();
        if let Some(top) = self.stack.last_mut() {
            top.panel.clear_focus();
            top.panel.keyboard = keyboard;
            top.size = OUTDATED;
        }
    }

    /// End of the credits scroll: back to the screen that opened it.
    fn close_roll(&mut self) {
        self.roll = None;
        let keyboard = self.stack.last().is_some_and(|s| s.panel.keyboard);
        self.returned(keyboard);
    }

    /// Values of the game rules received (first answer only, like the game).
    pub fn game_rules(&mut self, values: Vec<(String, String)>) {
        if self.world.rules.is_none() && self.stack.iter().any(|s| s.id == Id::GameRules) {
            self.world.rules = Some(values);
            self.rebuild();
        }
    }

    /// Top screen.
    pub fn top(&self) -> Option<Id> {
        self.stack.last().map(|s| s.id)
    }

    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Key of the friends list with a menu open: it opens the list over the pause menu and closes it,
    /// unless it goes to its search field. `None`: the key is not for it.
    pub(crate) fn friends_key(&mut self, o: &mut Options) -> Option<Vec<Action>> {
        let top = self.stack.last()?;
        let mut out = Vec::new();
        match top.id {
            Id::Friends if !top.panel.typing() => self.pop(o, &mut out),
            Id::Pause => self.open(Id::Friends, false),
            _ => return None,
        }
        Some(out)
    }

    /// True if the top screen is waiting for the key of a reassignment (physical code required).
    pub fn waiting_key(&self) -> bool {
        self.stack.last().is_some_and(|s| s.waiting.is_some())
    }

    /// Top screen.
    pub fn top_id(&self) -> Option<Id> {
        self.stack.last().map(|s| s.id)
    }

    pub fn close_all(&mut self) {
        self.stack.clear();
        self.aside.clear();
    }

    /// A server dialog takes the place of the open screens. True if their last input was Tab or an
    /// arrow.
    pub fn set_aside(&mut self) -> bool {
        let keyboard = self.stack.last().is_some_and(|s| s.panel.keyboard);
        self.aside = std::mem::take(&mut self.stack);
        keyboard
    }

    /// The dialog closed: the screens it took the place of are back.
    pub fn bring_back(&mut self) {
        let aside = std::mem::take(&mut self.aside);
        if self.stack.is_empty() {
            self.stack = aside;
            // The window, the texts or the game may have changed since.
            if let Some(top) = self.stack.last_mut()
                && top.size.0 >= 0
            {
                top.size = OUTDATED;
            }
        }
    }

    pub fn is_aside(&self) -> bool {
        !self.aside.is_empty()
    }

    /// Opens a screen over the game itself: no key pressed out of a screen counts as the last input,
    /// Escape included, so nothing has the focus until Tab or an arrow.
    pub(crate) fn open_over_game(&mut self, id: Id) {
        self.open(id, false);
    }

    /// Opens a screen over the others; `keyboard`: opened by keyboard (initial focus).
    pub fn open(&mut self, id: Id, keyboard: bool) {
        if crate::world_options::is_overlay(id) {
            self.world.social_opened();
        }
        if let Some(left) = self.stack.last_mut() {
            left.panel.clear_focus();
        }
        let mut panel = Panel::default();
        panel.keyboard = keyboard;
        self.stack.push(Screen {
            id,
            panel,
            title: Vec::new(),
            size: (-1, -1),
            opts: Vec::new(),
            pending: Vec::new(),
            waiting: None,
            shown: Vec::new(),
            max_scale: 1,
            lang_pick: None,
            warning: None,
        });
    }

    /// Layout of the top screen, and of the one seen around it if it is a panel.
    fn layout(&mut self, gui: &Gui, o: &Options) {
        let Some(top) = self.stack.len().checked_sub(1) else { return };
        if top > 0 && crate::world_options::is_overlay(self.stack[top].id) {
            self.layout_at(top - 1, gui, o);
            self.stack[top - 1].panel.clear_focus();
        }
        self.layout_at(top, gui, o);
    }

    /// Layout if the size or the resources changed; focus, scroll and chosen language kept.
    fn layout_at(&mut self, i: usize, gui: &Gui, o: &Options) {
        let size = (gui.width as i32, gui.height as i32);
        let langs = &self.languages;
        let world = &mut self.world;
        let s = &mut self.stack[i];
        if s.size == size {
            return;
        }
        // Built again in place, a screen keeps its focus; a new one gets its initial focus, and so does
        // the pause menu when it is laid out again (resize, return from another screen).
        let first = s.panel.widgets.is_empty() || (s.id == Id::Pause && s.size != (-2, -2));
        let focus_id = s.panel.focus.and_then(|i| s.panel.widgets.get(i)).map(|w| w.id);
        let scroll = s.panel.list.as_ref().map(|l| l.scroll);
        let keyboard = s.panel.keyboard;
        let search = s.panel.get(SEARCH).and_then(|w| match &w.kind {
            Kind::Field(t) => Some(t.value()),
            _ => None,
        });
        if s.id == Id::Language && s.panel.list.is_some() {
            s.lang_pick = Some(s.chosen_language().cloned());
        }
        s.size = size;
        s.max_scale = crate::gui::auto_scale(gui.width as u32 * gui.scale, gui.height as u32 * gui.scale);
        s.title = chars(&crate::world_options::own_title(s.id, gui, world).unwrap_or_else(|| tr(&gui.lang, s.id.title(), &[])));
        build(s, gui, o, langs, world, search.as_deref().unwrap_or(""));
        if !self.high_contrast_pack {
            disable_high_contrast(s, gui);
        }
        if (self.outside || !self.improved_minecarts)
            && let Some(w) = option_widget(s, &ROTATE_WITH_MINECART)
        {
            w.active = false;
        }
        narrator_button(s, gui, o, self.voice);
        if let Some(l) = &mut s.panel.list {
            l.inworld = !self.outside;
        }
        if let (Some(l), Some(sc)) = (&mut s.panel.list, scroll) {
            l.set_scroll(sc);
        }
        if first {
            s.panel.focus = None;
            s.panel.initial_focus(keyboard);
            if matches!(s.id, Id::Language | Id::GameRules) {
                s.panel.focus = s.panel.widgets.iter().position(|w| w.id == SEARCH);
            }
        } else {
            s.panel.keyboard = keyboard;
            s.panel.focus = focus_id.and_then(|id| s.panel.widgets.iter().position(|w| w.id == id));
        }
    }

    /// Closes the top screen: deferred sliders applied, options written.
    fn pop(&mut self, o: &mut Options, out: &mut Vec<Action>) {
        let Some(mut s) = self.stack.pop() else { return };
        let applied = apply_pending(&mut s, o, true);
        if applied {
            out.push(Action::Changed);
        }
        match s.id {
            Id::Pause | Id::Paused => {}
            Id::Language => {
                if let Some(code) = s.chosen_language()
                    && code != o.s("lang")
                {
                    o.set("lang", Val::S(code.clone()));
                    out.push(Action::Language(code.clone()));
                }
                out.push(Action::Save);
            }
            _ => out.push(Action::Save),
        }
        // The screen below is laid out again (values changed in the sub-screen); the last screen over
        // the world gives it back.
        if self.is_open() {
            self.returned(s.panel.keyboard);
        } else if !self.outside {
            out.push(Action::Resume);
        }
    }

    fn handle(&mut self, gui: &Gui, o: &mut Options, events: Vec<Event>) -> Vec<Action> {
        let mut out = Vec::new();
        for e in events {
            let Some(top) = self.stack.last_mut() else { break };
            let id = top.id;
            let mut next: Option<Next> = None;
            match (id, e) {
                (Id::Pause, Event::Press(RETURN)) => next = Some(Next::Clear),
                (Id::Pause, Event::Press(ADVANCEMENTS)) => out.push(Action::Advancements(top.panel.keyboard)),
                (Id::Pause, Event::Press(STATS)) => out.push(Action::Stats(top.panel.keyboard)),
                (Id::Pause, Event::Press(OPTIONS)) => next = Some(Next::Open(Id::Options, top.panel.keyboard)),
                (Id::Pause, Event::Press(WORLD_OPTIONS)) => {
                    self.world.start_world_options();
                    next = Some(Next::Open(Id::WorldOptions, top.panel.keyboard));
                }
                (Id::Pause, Event::Press(SOCIAL)) => next = Some(Next::Open(Id::Social, top.panel.keyboard)),
                (Id::Pause, Event::Press(FRIENDS)) => next = Some(Next::Open(Id::Friends, top.panel.keyboard)),
                (Id::Pause, Event::Press(b @ (REPORT_BUGS | FEEDBACK))) => {
                    self.world.url = (if b == REPORT_BUGS { BUGS_URL } else { FEEDBACK_URL }).to_owned();
                    next = Some(Next::Open(Id::Confirm(Confirm::Link), top.panel.keyboard));
                }
                (Id::Pause, Event::Press(PAUSE_EXTRA)) => out.push(Action::PauseExtra),
                (Id::Options, Event::Press(ONLINE)) => next = Some(Next::Open(Id::Online, top.panel.keyboard)),
                (Id::Language, Event::Press(FONT)) => next = Some(Next::Open(Id::Font, top.panel.keyboard)),
                (id, e) if crate::world_options::owns(id) => {
                    let search = top.panel.get(SEARCH).and_then(|w| match &w.kind {
                        Kind::Field(t) => Some(t.value()),
                        _ => None,
                    });
                    let step = crate::world_options::handle(
                        id,
                        &e,
                        gui,
                        o,
                        &mut self.world,
                        &mut top.panel,
                        search.as_deref().unwrap_or(""),
                        &mut out,
                    );
                    next = match step {
                        crate::world_options::Step::None => None,
                        crate::world_options::Step::Rebuild => {
                            top.size = (-2, -2);
                            None
                        }
                        crate::world_options::Step::Pop(n) => Some(Next::PopN(n)),
                        crate::world_options::Step::Open(target) => Some(Next::Open(target, top.panel.keyboard)),
                        crate::world_options::Step::Replace(target) => Some(Next::Replace(target, top.panel.keyboard)),
                    };
                }
                (Id::Pause, Event::Press(DISCONNECT)) => {
                    if let Some(w) = top.panel.get_mut(DISCONNECT) {
                        w.active = false;
                    }
                    out.push(Action::Disconnect);
                }
                (_, Event::Press(DONE)) => next = Some(Next::Pop),
                (Id::Keybinds, Event::Press(RESET_ALL)) => {
                    for k in KEYS {
                        o.reset(&format!("key_{}", k.0));
                    }
                    top.size = (-2, -2);
                    out.push(Action::Save);
                }
                (Id::Keybinds, Event::Press(b)) if (BIND..BIND + KEYS.len() as u32).contains(&b) => {
                    top.waiting = Some((b - BIND) as usize);
                    top.size = (-2, -2);
                }
                (Id::Keybinds, Event::Press(b)) if (RESET..RESET + KEYS.len() as u32).contains(&b) => {
                    o.reset(&format!("key_{}", KEYS[(b - RESET) as usize].0));
                    top.size = (-2, -2);
                    out.push(Action::Save);
                }
                (Id::Accessibility, Event::Press(ACCESSIBILITY_GUIDE)) => {
                    self.world.url = ACCESSIBILITY_URL.to_owned();
                    next = Some(Next::Open(Id::Confirm(Confirm::Link), top.panel.keyboard));
                }
                (Id::Language, Event::Edit(SEARCH)) => {
                    // The filter replaces the entries: nothing is highlighted any more.
                    if let Some(l) = &mut top.panel.list {
                        l.selected = None;
                    }
                    top.size = (-2, -2);
                }
                (Id::Language, Event::Activate(_)) => next = Some(Next::Pop),
                (_, e) => {
                    let Some(opt) = event_opt(top, &e) else { continue };
                    match (opt, e) {
                        (Opt::Nav(target, _), Event::Press(_)) => next = Some(Next::Open(target, top.panel.keyboard)),
                        (Opt::Packs(_), Event::Press(_)) => out.push(Action::ResourcePacks),
                        (Opt::Link(_, url), Event::Press(_)) => {
                            self.world.url = url.to_owned();
                            next = Some(Next::Open(Id::Confirm(Confirm::Link), top.panel.keyboard));
                        }
                        (_, Event::Cycle(_, dir)) => {
                            cycle(o, &opt, dir, top.max_scale);
                            if opt == Opt::Bool(HIGH_CONTRAST, HIGH_CONTRAST_LABEL) {
                                out.push(Action::HighContrast(o.b(HIGH_CONTRAST)));
                            }
                            if opt == Opt::Narrator {
                                out.push(Action::Narrator);
                            }
                            // Skin parts: written when the screen closes (§ 3.11).
                            if id != Id::Skin {
                                out.push(Action::Save);
                            }
                            out.push(Action::Changed);
                            top.size = (-2, -2);
                        }
                        (Opt::Slider(key, _), Event::Slide(_, v)) => {
                            set_slider(top, o, key, pos_value(key, v), &mut out);
                        }
                        (Opt::Slider(key, _), Event::Step(wid, dir)) => {
                            let k = slider_kind(key);
                            if let Some((lo, hi)) = int_range(k) {
                                let cur = match top.pending.iter().find(|p| p.0 == key) {
                                    Some((_, Val::I(i), _)) => *i,
                                    _ => current_int(key, o, k),
                                };
                                let n = (cur + dir).clamp(lo, hi);
                                set_slider(top, o, key, int_value(k, n), &mut out);
                                if let Some(w) = top.panel.get_mut(wid)
                                    && let Kind::Slider { value, .. } = &mut w.kind
                                {
                                    *value = if let Sk::Preset = k { slider_pos(key, o) } else { int_pos(n, lo, hi) };
                                }
                            }
                        }
                        (Opt::Slider(key, _), Event::SlideEnd(wid)) if !deferred(key) => {
                            // Handle re-aligned to the retained value.
                            let p = slider_pos(key, o);
                            if let Some(w) = top.panel.get_mut(wid)
                                && let Kind::Slider { value, .. } = &mut w.kind
                            {
                                *value = p;
                            }
                        }
                        _ => {}
                    }
                }
            }
            match next {
                Some(Next::Clear) => {
                    self.clicks += self.stack.last_mut().map_or(0, |s| std::mem::take(&mut s.panel.clicks));
                    self.stack.clear();
                    out.push(Action::Resume);
                }
                Some(Next::Open(target, kb)) => {
                    self.clicks += self.stack.last_mut().map_or(0, |s| std::mem::take(&mut s.panel.clicks));
                    self.open(target, kb);
                }
                Some(Next::Replace(target, kb)) => {
                    self.clicks += self.stack.pop().map_or(0, |s| s.panel.clicks);
                    self.open(target, kb);
                }
                Some(Next::Pop) => {
                    self.clicks += self.stack.last_mut().map_or(0, |s| std::mem::take(&mut s.panel.clicks));
                    self.pop(o, &mut out);
                }
                Some(Next::PopN(n)) => {
                    self.clicks += self.stack.last_mut().map_or(0, |s| std::mem::take(&mut s.panel.clicks));
                    for _ in 0..n {
                        self.pop(o, &mut out);
                    }
                }
                None => {}
            }
        }
        if let Some(s) = self.stack.last_mut() {
            self.clicks += std::mem::take(&mut s.panel.clicks);
            refresh_labels(s, gui, o);
            narrator_button(s, gui, o, self.voice);
        }
        out
    }

    /// Deferred sliders due (600 ms); to call every tick.
    pub fn tick(&mut self, o: &mut Options) -> Vec<Action> {
        let Some(s) = self.stack.last_mut() else { return Vec::new() };
        if apply_pending(s, o, false) { vec![Action::Changed] } else { Vec::new() }
    }

    pub fn motion(&mut self, gui: &Gui, o: &mut Options, m: (f32, f32)) -> Vec<Action> {
        if self.roll.is_some() {
            return Vec::new();
        }
        self.layout(gui, o);
        let mut ev = Vec::new();
        if let Some(s) = self.stack.last_mut() {
            s.panel.motion(m, &mut ev);
        }
        self.handle(gui, o, ev)
    }

    pub fn press(&mut self, gui: &Gui, o: &mut Options, m: (f32, f32), button: u8, shift: bool) -> Vec<Action> {
        if self.roll.is_some() {
            return Vec::new();
        }
        self.layout(gui, o);
        // Reassignment pending: the mouse button becomes the key.
        if let Some(s) = self.stack.last_mut()
            && let Some(k) = s.waiting.take()
        {
            o.set(&format!("key_{}", KEYS[k].0), Val::S(options::mouse_name(button)));
            s.size = (-2, -2);
            return vec![Action::Save];
        }
        let mut ev = Vec::new();
        if let Some(s) = self.stack.last_mut() {
            self.world.searching = s.panel.typing();
            match crate::world_options::clicked(s.id, gui, &self.world, &mut s.panel, m, button) {
                Some(events) => ev = events,
                None => s.panel.press(m, button, shift, &mut ev),
            }
        }
        self.handle(gui, o, ev)
    }

    pub fn release(&mut self, gui: &Gui, o: &mut Options) -> Vec<Action> {
        self.layout(gui, o);
        let mut ev = Vec::new();
        if let Some(s) = self.stack.last_mut() {
            s.panel.release(&mut ev);
        }
        self.handle(gui, o, ev)
    }

    /// Wheel; with Ctrl on the video screen it steps the interface scale instead (never to
    /// automatic, list back to the top), and does nothing else.
    pub fn wheel(&mut self, gui: &Gui, o: &mut Options, m: (f32, f32), dy: f64, ctrl: bool) -> Vec<Action> {
        self.layout(gui, o);
        let mut ev = Vec::new();
        if let Some(s) = self.stack.last_mut() {
            if s.id == Id::Video && ctrl {
                if let Some(v) = wheel_scale(o.i("guiScale"), s.max_scale, dy) {
                    o.set("guiScale", Val::I(v));
                    if let Some(l) = s.panel.list.as_mut() {
                        l.set_scroll(0.0);
                    }
                    s.size = (-2, -2);
                    return vec![Action::Changed];
                }
                return Vec::new();
            }
            s.panel.wheel(m, dy, &mut ev);
        }
        self.handle(gui, o, ev)
    }

    /// Key released: only the credits scroll uses it (acceleration, rewind).
    pub fn key_release(&mut self, k: KeyCode) {
        if let Some(r) = &mut self.roll {
            r.key(k, false);
        }
    }

    /// Key pressed: pending reassignment, components, then Escape (previous screen;
    /// pause menu: back to the game).
    pub fn key(&mut self, gui: &Gui, o: &mut Options, k: KeyCode, mods: ModifiersState) -> Vec<Action> {
        if let Some(r) = &mut self.roll {
            if r.key(k, true) {
                self.close_roll();
            }
            return Vec::new();
        }
        self.layout(gui, o);
        if let Some(s) = self.stack.last_mut()
            && let Some(i) = s.waiting
        {
            let name = if k == KeyCode::Escape { options::UNBOUND } else { options::key_name(k) };
            // A key without a name binds nothing: the screen keeps waiting.
            if name == options::UNBOUND && k != KeyCode::Escape {
                return Vec::new();
            }
            s.waiting = None;
            o.set(&format!("key_{}", KEYS[i].0), Val::S(name.to_owned()));
            s.size = (-2, -2);
            return vec![Action::Save];
        }
        // Other players: their own key closes them, unless it goes to the search field.
        if self.stack.last().is_some_and(|s| s.id == Id::Social && !s.panel.typing())
            && options::key_name(k) == o.s("key_key.otherPlayers")
        {
            let mut out = Vec::new();
            self.pop(o, &mut out);
            return out;
        }
        let mut ev = Vec::new();
        let used = match self.stack.last_mut() {
            Some(s) => {
                self.world.searching = s.panel.typing();
                if let Some(e) = crate::world_options::ctrl_tab(s.id, &self.world, &mut s.panel, k, mods) {
                    ev.push(e);
                    true
                } else if crate::world_options::is_overlay(s.id) {
                    crate::world_options::key(s.id, &self.world, &mut s.panel, k, mods, &mut ev)
                } else {
                    s.panel.key(k, mods, &mut ev)
                }
            }
            None => return Vec::new(),
        };
        let mut out = self.handle(gui, o, ev);
        if !used && k == KeyCode::Escape {
            let keyboard = self.stack.last().is_some_and(|s| s.panel.keyboard);
            match self.stack.last().map(|s| s.id) {
                Some(id) if crate::world_options::owns(id) => match crate::world_options::escape(id, &mut self.world) {
                    crate::world_options::Step::Open(target) => self.open(target, keyboard),
                    crate::world_options::Step::Pop(n) => {
                        for _ in 0..n {
                            self.pop(o, &mut out);
                        }
                    }
                    _ => {}
                },
                Some(Id::Language) => {
                    // Left without confirming: the language highlighted is not applied.
                    if let Some(l) = self.stack.last_mut().and_then(|s| s.panel.list.as_mut()) {
                        l.selected = None;
                    }
                    self.pop(o, &mut out);
                }
                _ => self.pop(o, &mut out),
            }
        }
        out
    }

    pub fn typed(&mut self, gui: &Gui, o: &mut Options, s: &str) -> Vec<Action> {
        self.layout(gui, o);
        let mut ev = Vec::new();
        if let Some(sc) = self.stack.last_mut() {
            sc.panel.typed(s, &mut ev);
        }
        self.handle(gui, o, ev)
    }

    /// Drawing of the top screen (§ 1.12): menu background, title, components, tooltip.
    pub fn draw(
        &mut self,
        gui: &mut Gui,
        q: &wgpu::Queue,
        o: &Options,
        mouse: Option<(f32, f32)>,
        time: f64,
        heads: crate::world_options::Heads<'_>,
    ) {
        if let Some(r) = &mut self.roll {
            r.draw(gui, q, o.i("menuBackgroundBlurriness"));
            if r.finished(gui.height) {
                self.close_roll();
            }
            return;
        }
        self.layout(gui, o);
        if let Some(s) = self.stack.last().filter(|s| s.id == Id::Paused) {
            // Neither blur nor veil nor button: the game stays visible under the title.
            gui.next_layer();
            widgets::centered(gui, q, &s.title, gui.width as i32 / 2, 10, 0xffff_ffff);
            return;
        }
        let n = self.stack.len();
        let popup = n >= 2 && self.stack.last().is_some_and(|s| crate::world_options::is_popup(s.id));
        let overlay = self.stack.last().is_some_and(|s| crate::world_options::is_overlay(s.id));
        let blur = o.i("menuBackgroundBlurriness");
        gui.next_layer();
        if overlay && (n >= 2 || self.outside) {
            // Panel over the screen that opened it, blurred: the title screen is already drawn.
            if n >= 2 {
                widgets::menu_background(gui, 0, !self.outside);
                gui.next_layer();
                let below = &mut self.stack[n - 2];
                widgets::centered(gui, q, &below.title, gui.width as i32 / 2, title_y(below.id), 0xffff_ffff);
                below.panel.draw(gui, q, None, time);
                // The screen below asks for no cursor: only the one on top has the last input.
                widgets::take_cursor();
                gui.next_layer();
            }
            gui.blur(blur);
        } else {
            widgets::menu_background(gui, blur, !self.outside);
        }
        gui.next_layer();
        if popup {
            // Pop-up window: screen below frozen, veil, then the window.
            let below = &mut self.stack[n - 2];
            widgets::centered(gui, q, &below.title, gui.width as i32 / 2, 12, 0xffff_ffff);
            below.panel.draw(gui, q, None, time);
            widgets::take_cursor();
            gui.next_layer();
            widgets::ingame_background(gui);
            gui.next_layer();
        }
        let Some(s) = self.stack.last_mut() else { return };
        let (w, h) = (gui.width as i32, gui.height as i32);
        // Video screen: red "restart required" banner under the title, the two lines
        // (9 + 2 + 9) centred in the 33 header.
        let restart = s.id == Id::Video && restart_required(o);
        let title_y = if restart { 6 } else { title_y(s.id) };
        widgets::centered(gui, q, &s.title, w / 2, title_y, 0xffff_ffff);
        let warning = if restart {
            Some(("options.restartRequired", title_y + 11, 0xffdf_5050))
        } else if s.id == Id::Language {
            Some(("options.languageAccuracyWarning", h - 45, 0xffba_baba))
        } else {
            None
        };
        if let Some((key, y, color)) = warning {
            let generation = gui.lang.generation;
            if s.warning.as_ref().is_none_or(|(g, _)| *g != generation) {
                s.warning = Some((generation, chars(&tr(&gui.lang, key, &[]))));
            }
            if let Some((_, text)) = &s.warning {
                widgets::centered(gui, q, text, w / 2, y, color);
            }
        }
        // Conflicting keys: yellow bar to the left of the button (§ 3.10).
        if s.id == Id::Keybinds
            && let Some(l) = &s.panel.list
        {
            let clip = [l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h) as f32];
            gui.set_clip(Some(clip));
            for wd in s.panel.widgets.iter().filter(|wd| (BIND..RESET).contains(&wd.id) && !wd.tooltip.is_empty()) {
                let (x, y, _, hh) = s.panel.rect(wd);
                let (x, mid) = (x - 6, y + hh / 2);
                gui.fill(x as f32, (mid - 9) as f32, (x + 3) as f32, (mid + 8) as f32, 0xffff_ff00);
            }
            gui.set_clip(None);
        }
        crate::world_options::draw(s.id, gui, q, &self.world, &s.panel, time);
        if crate::world_options::is_social(s.id) {
            let (id, world) = (s.id, &self.world);
            let look = (crate::world_options::Look::of(&s.panel, mouse), time);
            crate::world_options::draw_social(id, gui, q, world, &s.panel, look, heads);
            if id == Id::PlayerOptions && !self.outside {
                crate::world_options::draw_portrait(gui, world, mouse, time);
            }
            s.panel.draw_with(gui, q, mouse, time, &mut |g, q, l| {
                crate::world_options::draw_rows(id, g, q, world, l, look, heads);
            });
        } else {
            s.panel.draw(gui, q, mouse, time);
        }
    }
}

/// Top of the title of a screen.
fn title_y(id: Id) -> i32 {
    match id {
        Id::Pause => 40,
        Id::Language | Id::GameRules => 4,
        id if crate::world_options::is_social(id) => 6,
        _ => 12,
    }
}

/// Stack change requested by an event.
enum Next {
    Clear,
    Open(Id, bool),
    Replace(Id, bool),
    Pop,
    PopN(usize),
}

/// Setting associated with a component event.
fn event_opt(s: &Screen, e: &Event) -> Option<Opt> {
    let id = match e {
        Event::Press(i) | Event::Cycle(i, _) | Event::Slide(i, _) | Event::SlideEnd(i) | Event::Step(i, _) => *i,
        _ => return None,
    };
    id.checked_sub(OPT_BASE).and_then(|i| s.opts.get(i as usize)).copied()
}

/// Next / previous value of a cyclic button (§ 1.4).
fn cycle(o: &mut Options, opt: &Opt, dir: i32, max_scale: u32) {
    let step = |n: usize, cur: usize| ((cur as i32 + dir).rem_euclid(n as i32)) as usize;
    match *opt {
        Opt::Bool(key, _) => {
            let v = !o.b(key);
            set_quality(o, key, Val::B(v));
        }
        Opt::Choice(key, _, values) => {
            let ty = o.ty(key);
            let cur = match ty {
                Some(Ty::Bool) => o.b(key).to_string(),
                Some(Ty::Int(..)) => o.i(key).to_string(),
                _ => o.s(key).to_owned(),
            };
            let i = values.iter().position(|v| v.0 == cur).unwrap_or(0);
            let next = values[step(values.len(), i)].0;
            let v = match ty {
                Some(Ty::Bool) => Val::B(next == "true"),
                Some(Ty::Int(..)) => Val::I(next.parse().unwrap_or(0)),
                _ => Val::S(next.to_owned()),
            };
            set_quality(o, key, v);
        }
        Opt::GuiScale => {
            // Automatic (0), then 1..maximum.
            let n = max_scale as usize + 1;
            let cur = (o.i("guiScale").max(0) as usize).min(max_scale as usize);
            o.set("guiScale", Val::I(step(n, cur) as i32));
        }
        Opt::Device => {
            // Default, then the devices present (listed at the click, like the game).
            let mut list = vec![String::new()];
            list.extend(rc_audio::output_devices());
            let cur = list.iter().position(|d| d == o.s("soundDevice")).unwrap_or(0);
            let next = list.swap_remove(step(list.len(), cur));
            o.set("soundDevice", Val::S(next));
        }
        Opt::Narrator => crate::narrator::Status::step(o, dir),
        _ => {}
    }
}

/// Row of the language list to highlight: the code held over earlier builds (`pick`, `Some(None)`
/// meaning none), else the saved language `saved`; also the saved one when the code held is no
/// longer a language (gone with its pack).
fn language_row(shown: &[String], langs: &[Language], pick: Option<&Option<String>>, saved: &str) -> Option<usize> {
    let code = match pick {
        Some(None) => return None,
        Some(Some(code)) if langs.iter().any(|l| l.code == *code) => code,
        _ => saved,
    };
    shown.iter().position(|c| c == code)
}

/// Assignment; a "quality" setting switches the preset to Custom, the
/// preset itself applies (§ 3.1, 3.5).
fn set_quality(o: &mut Options, key: &str, v: Val) {
    let changed = o.set(key, v);
    if key == "graphicsPreset" {
        o.apply_preset();
    } else if changed && options::QUALITY.contains(&key) {
        o.set("graphicsPreset", Val::S("custom".into()));
    }
}

/// New value of a slider: immediate, or deferred (renderDistance…).
fn set_slider(s: &mut Screen, o: &mut Options, key: &'static str, v: Val, out: &mut Vec<Action>) {
    if deferred(key) {
        s.pending.retain(|p| p.0 != key);
        s.pending.push((key, v, Instant::now()));
    } else {
        let before = o.f(key);
        let deferred_before: Vec<i32> = s.pending.iter().map(|p| o.i(p.0)).collect();
        set_quality(o, key, v);
        // Like the game's preset, which resets the slider of each option it moves: a deferred value
        // whose option changed is dropped (it would come back after 600 ms and turn the preset into
        // Custom). Options left as they were keep theirs.
        let mut old = deferred_before.into_iter();
        s.pending.retain(|p| old.next() == Some(o.i(p.0)));
        out.push(Action::Changed);
        // Volume of a category changed: sound preview (played only outside the world).
        if let Some(c) = key.strip_prefix("soundCategory_").and_then(rc_audio::Category::from_name)
            && o.f(key) != before
        {
            out.push(Action::SoundPreview(c, o.f(key) as f32));
        }
        if key == "graphicsPreset" {
            // All the quality sliders move with the preset.
            s.size = (-2, -2);
        }
    }
}

/// Deferred sliders due (or all if `all`); returns true if a value was applied.
fn apply_pending(s: &mut Screen, o: &mut Options, all: bool) -> bool {
    let mut applied = false;
    let mut keep = Vec::new();
    for (k, v, t) in std::mem::take(&mut s.pending) {
        if all || t.elapsed().as_millis() >= 600 {
            set_quality(o, k, v);
            applied = true;
        } else {
            keep.push((k, v, t));
        }
    }
    s.pending = keep;
    applied
}

/// Labels recomputed (values changed, deferred sliders pending).
fn refresh_labels(s: &mut Screen, gui: &Gui, o: &Options) {
    for w in &mut s.panel.widgets {
        let Some(opt) = w.id.checked_sub(OPT_BASE).and_then(|i| s.opts.get(i as usize)) else { continue };
        if w.id >= BIND {
            continue;
        }
        let pending = match opt {
            Opt::Slider(k, _) => s.pending.iter().find(|p| p.0 == *k).map(|p| &p.1),
            _ => None,
        };
        w.msg = chars(&opt_label(&gui.lang, o, opt, pending, s.max_scale));
        if matches!(opt, Opt::Choice(GRAPHICS_API, ..)) {
            w.set_tooltip(gui, &graphics_api_tooltip(gui, o));
        }
        if matches!(opt, Opt::Bool(DIRECTIONAL_AUDIO, _)) {
            w.set_tooltip(gui, &tr(&gui.lang, directional_audio_tooltip(o), &[]));
        }
        // Maximum anisotropy: a slider showing its value, active only with the anisotropic
        // filtering (which the filtering button or the preset can change on this screen).
        if matches!(opt, Opt::Slider(MAX_ANISOTROPY, _)) {
            w.active = o.i("textureFiltering") == 2;
        }
    }
}

/// Component of a setting.
#[allow(clippy::too_many_arguments)]
fn opt_widget(gui: &Gui, o: &Options, opt: &Opt, id: u32, x: i32, y: i32, w: i32, max_scale: u32) -> Widget {
    let msg = chars(&opt_label(&gui.lang, o, opt, None, max_scale));
    let mut wd = match *opt {
        Opt::Slider(key, _) => Widget::new(
            id,
            Kind::Slider { value: slider_pos(key, o), steps: slider_steps(key), adjusting: false },
            x,
            y,
            w,
            20,
            msg,
        ),
        Opt::Nav(..) | Opt::Packs(..) | Opt::Link(..) => Widget::new(id, Kind::Button, x, y, w, 20, msg),
        Opt::Off(_) | Opt::OffValue(..) => Widget::new(id, Kind::Button, x, y, w, 20, msg).inactive(),
        _ => Widget::new(id, Kind::Cycle, x, y, w, 20, msg),
    };
    // Tooltips specific to certain settings (`<key>.tooltip`).
    let tip = match *opt {
        Opt::Bool(IMPROVED_TRANSPARENCY, _) => "options.improvedTransparency.oitWithCloudsInFog.tooltip".into(),
        // `….button` (new Realms): tooltip without this suffix.
        Opt::Bool(_, name) | Opt::Choice(_, name, _) | Opt::Slider(_, name) => {
            format!("{}.tooltip", name.strip_suffix(".button").unwrap_or(name))
        }
        _ => String::new(),
    };
    if matches!(*opt, Opt::Choice(GRAPHICS_API, ..)) {
        wd.set_tooltip(gui, &graphics_api_tooltip(gui, o));
    } else if matches!(*opt, Opt::Bool(DIRECTIONAL_AUDIO, _)) {
        wd.set_tooltip(gui, &tr(&gui.lang, directional_audio_tooltip(o), &[]));
    } else if !tip.is_empty() && gui.lang.map.contains_key(&tip) {
        wd.set_tooltip(gui, &tr(&gui.lang, &tip, &[]));
    }
    wd
}

/// Widget of option `opt` on the screen, if it shows it.
fn option_widget<'s>(s: &'s mut Screen, opt: &Opt) -> Option<&'s mut Widget> {
    let i = s.opts.iter().position(|o| o == opt)?;
    s.panel.get_mut(OPT_BASE + i as u32)
}

/// Label of the narrator button: its value, or that no voice is available.
pub(crate) fn narrator_label(lang: &rc_text::Lang, o: &Options, voice: bool) -> String {
    let value = if voice {
        crate::narrator::Status::of(o).name(lang)
    } else {
        tr(lang, "options.narrator.notavailable", &[])
    };
    tr(lang, "options.generic_value", &[tr(lang, "options.narrator", &[]), value])
}

/// Narrator button of the screen, if it has one: its value, inactive without a voice.
fn narrator_button(s: &mut Screen, gui: &Gui, o: &Options, voice: bool) {
    let Some(i) = s.opts.iter().position(|o| *o == Opt::Narrator) else { return };
    if let Some(w) = s.panel.get_mut(OPT_BASE + i as u32) {
        w.active = voice;
        w.msg = chars(&narrator_label(&gui.lang, o, voice));
    }
}

/// "High Contrast" switch without its pack: inactive, with the error tooltip instead of its own.
fn disable_high_contrast(s: &mut Screen, gui: &Gui) {
    if let Some(w) = option_widget(s, &Opt::Bool(HIGH_CONTRAST, HIGH_CONTRAST_LABEL)) {
        w.active = false;
        w.set_tooltip(gui, &tr(&gui.lang, &format!("{HIGH_CONTRAST_LABEL}.error.tooltip"), &[]));
    }
}

/// Tooltip of a key also bound to other actions: their names on one line, comma separated.
fn duplicate_tooltip(lang: &rc_text::Lang, others: &[String]) -> String {
    tr(lang, "controls.keybinds.duplicateKeybinds", &[others.join(", ")])
}

/// Interface scale after a Ctrl+wheel notch: automatic (0) counts as one above the maximum,
/// the sign of the notch moves by one, and the result must stay within 1..=max (automatic is
/// never reached by the wheel); None leaves the scale unchanged.
fn wheel_scale(cur: i32, max: u32, dy: f64) -> Option<i32> {
    let max = max as i32;
    let from = if cur == 0 { max + 1 } else { cur };
    let to = from + dy.signum() as i32 * i32::from(dy != 0.0);
    (to != 0 && (0..=max).contains(&to)).then_some(to)
}

/// Graphics API setting, applied at the next startup (`gpu_backend`).
const GRAPHICS_API: &str = "preferredGraphicsBackend";
const MAX_ANISOTROPY: &str = "maxAnisotropyBit";
const DIRECTIONAL_AUDIO: &str = "directionalAudio";
const IMPROVED_TRANSPARENCY: &str = "improvedTransparency";

/// Tooltip of the directional audio switch: one per state.
fn directional_audio_tooltip(o: &Options) -> &'static str {
    if o.b(DIRECTIONAL_AUDIO) { "options.directionalAudio.on.tooltip" } else { "options.directionalAudio.off.tooltip" }
}

/// A value applied only at startup has changed since launch (red banner of
/// the video screen).
fn restart_required(o: &Options) -> bool {
    o.s(GRAPHICS_API) != crate::gpu_backend::startup_preference()
}

/// Graphics API tooltip: "restart required" if the value differs from that of the
/// startup, then the general text (an empty line between them, like the game).
fn graphics_api_tooltip(gui: &Gui, o: &Options) -> String {
    let t = |k: &str| tr(&gui.lang, k, &[]);
    let mut lines = Vec::new();
    if restart_required(o) {
        lines.push(t("options.needsRestart"));
        lines.push(String::new());
    }
    lines.push(t("options.graphicsApi.tooltip"));
    lines.join("\n")
}

/// Row of an option list starting `top` px into the list (§ 3.3): y of its widgets and height.
/// The entry begins at `2 + top`, its content 2 px lower; a section title sits in that content
/// below its top margin (18, none for the first row) and takes 18 more.
fn row_layout(row: &Row, top: i32, first: bool) -> (i32, i32) {
    let content = 2 + top + 2;
    match row {
        Row::Header(_) => {
            let margin = if first { 0 } else { 18 };
            (content + margin, margin + 18)
        }
        Row::Big(_) | Row::Pair(..) => (content, 25),
    }
}

/// The friends list of the Microsoft account can be shown: never in a demo or with
/// `--offlineDeveloperMode`, like the game, nor while the account has it off (the game then offers to
/// turn it on, which writes to the account).
pub(crate) fn friends_available() -> bool {
    !rc_sim::demo::launch_demo() && rc_client::friends::available()
}

/// Friends button of the pause and title screens: message of the game; when the friends list is
/// not available it is inactive and has no tooltip.
pub(crate) fn friends_button(
    m: &dyn rc_text::Metrics,
    t: &dyn Fn(&str) -> String,
    id: u32,
    (x, y): (i32, i32),
    available: bool,
) -> Widget {
    let mut w = Widget::new(id, Kind::Icon("friends/friends", 16), x, y, 20, 20, chars(&t("gui.friends.open")));
    w.active = available;
    if available {
        w.set_tooltip(m, &t("gui.friends.open.tooltip"));
    }
    w
}

/// Components of a screen for a `W × H` interface.
fn build(
    s: &mut Screen,
    gui: &Gui,
    o: &Options,
    langs: &[Language],
    world: &mut crate::world_options::World,
    search: &str,
) {
    let (w, h) = (gui.width as i32, gui.height as i32);
    let t = |k: &str| tr(&gui.lang, k, &[]);
    s.opts.clear();
    let mut widgets = Vec::new();
    let mut list = None;
    let done = |x: i32, wd: i32| Widget::button(DONE, x, h - 26, wd, &t("gui.done"));
    match s.id {
        Id::Pause => {
            // Grid of 2 columns of 106 (§ 2.3), 212 × 166 (+ 24 with the server button),
            // placed at a quarter of the height.
            let extra = if world.pause_extra.is_some() { 24 } else { 0 };
            let gx = ((w - 212) as f32 * 0.5) as i32;
            let gy = ((h - 166 - extra) as f32 * 0.25) as i32;
            let b = |id, x, y, bw, k: &str| Widget::button(id, gx + x, gy + y, bw, &t(k));
            let icon = |id, x, sprite: &'static str, size: i32, k: &str| {
                // Tooltip message, like the pause icons of the game.
                Widget::new(id, Kind::Icon(sprite, size), gx + x, gy + 98, 20, 20, chars(&t(k))).with_tooltip(gui, &t(k))
            };
            widgets = vec![
                b(RETURN, 4, 50, 204, "menu.returnToGame"),
                // Advancements and statistics: screens of `progress_app.rs` (parent = pause).
                b(ADVANCEMENTS, 4, 74, 98, "gui.advancements"),
                b(STATS, 110, 74, 98, "gui.stats"),
            ];
            // Icons: friends of the Microsoft account, other players (none in a world closed to the
            // LAN), report a bug and give feedback (confirmed links).
            widgets.push(friends_button(gui, &t, FRIENDS, (gx + 60, gy + 98), friends_available()));
            let mut social = icon(SOCIAL, 84, "pause_menu/other_players", 16, "menu.other_players");
            if !social_opens(world.ctx.solo, world.ctx.host.port.is_some()) {
                social.active = false;
                social.set_tooltip(gui, &t("menu.other_players.no_players"));
            }
            widgets.push(social);
            widgets.push(icon(REPORT_BUGS, 108, "pause_menu/bug", 13, "menu.reportBugs"));
            widgets.push(icon(FEEDBACK, 132, "pause_menu/feedback", 20, "menu.sendFeedback"));
            // Button added by the server (dialog of the pause or server links).
            if let Some(label) = &world.pause_extra {
                widgets.push(
                    Widget::new(PAUSE_EXTRA, Kind::Button, gx + 4, gy + 122, 204, 20, label.clone())
                        .with_tooltip(gui, &t("menu.custom_options.tooltip")),
                );
            }
            widgets.push(b(OPTIONS, 4, 122 + extra, 98, "menu.options"));
            widgets.push(b(WORLD_OPTIONS, 110, 122 + extra, 98, "options.worldOptions.button"));
            // Singleplayer: "Save and quit to title".
            widgets.push(b(
                DISCONNECT,
                4,
                146 + extra,
                204,
                if crate::world_list::solo_open() { "menu.returnToMenu" } else { "menu.disconnect" },
            ));
        }
        Id::Paused => {}
        id if crate::world_options::owns(id) => {
            (widgets, list) = crate::world_options::build(id, gui, o, world, search);
        }
        Id::Options => {
            // Header of 61: field of view and "Online…" (§ 3.2); grid 2 × 5.
            let hx = (w - 308) / 2;
            s.opts.push(Opt::Slider("fov", "options.fov"));
            widgets.push(opt_widget(gui, o, &s.opts[0], OPT_BASE, hx, 29, 150, s.max_scale));
            widgets.push(Widget::button(ONLINE, hx + 158, 29, 150, &t("options.online")));
            let grid = [
                Opt::Nav(Id::Skin, "options.skinCustomisation"),
                Opt::Nav(Id::Sounds, "options.sounds"),
                Opt::Nav(Id::Video, "options.video"),
                Opt::Nav(Id::Controls, "options.controls"),
                Opt::Nav(Id::Language, "options.language"),
                Opt::Nav(Id::Chat, "options.chat"),
                Opt::Packs("options.resourcepack"),
                Opt::Nav(Id::Accessibility, "options.accessibility"),
                // Rustcraft sends no telemetry: inactive button, like the game when
                // telemetry is not permitted.
                Opt::Off("options.telemetry"),
                Opt::Nav(Id::Credits, "options.credits_and_attribution"),
            ];
            let gx = (w - 316) / 2;
            let gy = 91.min(h - 153);
            for (i, opt) in grid.iter().enumerate() {
                let (r, c) = (i as i32 / 2, i as i32 % 2);
                s.opts.push(*opt);
                let id = OPT_BASE + s.opts.len() as u32 - 1;
                let mut wd = opt_widget(gui, o, opt, id, gx + 158 * c + 4, gy + 24 * r, 150, s.max_scale);
                if *opt == Opt::Off("options.telemetry") {
                    wd.set_tooltip(gui, &t("options.telemetry.disabled"));
                }
                widgets.push(wd);
            }
            widgets.push(done((w - 200) / 2, 200));
        }
        Id::Keybinds => {
            // List with row width 340, entries of 20 (§ 3.10), sorted by category then order and name.
            let mut l = List::new(0, 33, w, h - 66, 340, 20);
            let mut order: Vec<usize> = (0..KEYS.len()).collect();
            let name = |i: usize| t(KEYS[i].0);
            order.sort_by(|&a, &b| (KEYS[a].2, KEYS[a].3, name(a)).cmp(&(KEYS[b].2, KEYS[b].3, name(b))));
            let left = l.row_left();
            let bar_x = left + 340 + 8;
            let (rx, bx) = (bar_x - 50 - 10, bar_x - 50 - 10 - 5 - 75);
            let mut top = 0;
            let mut cat: Option<Cat> = None;
            let bound = |i: usize| o.s(&format!("key_{}", KEYS[i].0)).to_owned();
            for &i in &order {
                if cat != Some(KEYS[i].2) {
                    cat = Some(KEYS[i].2);
                    // It takes the focus, like the titles of the other lists.
                    let (id, text) = (CATEGORY + KEYS[i].2 as u32, chars(&t(KEYS[i].2.key())));
                    let mut title = Widget::new(id, Kind::Title, l.x, 2 + top + 1, w, 17, text);
                    title.in_list = true;
                    widgets.push(title);
                    l.rows.push((2 + top, 20));
                    top += 20;
                }
                l.rows.push((2 + top, 20));
                let key = bound(i);
                let mut nl = Widget::new(
                    0,
                    Kind::Label { color: 0xffff_ffff, centered: false },
                    left + 2,
                    2 + top + 6,
                    150,
                    9,
                    chars(&name(i)),
                );
                nl.in_list = true;
                widgets.push(nl);
                // Conflicts: same key as another assignment, unless both are default.
                let others: Vec<String> = (0..KEYS.len())
                    .filter(|&j| {
                        j != i
                            && key != options::UNBOUND
                            && bound(j) == key
                            && !(o.is_default(&format!("key_{}", KEYS[i].0))
                                && o.is_default(&format!("key_{}", KEYS[j].0)))
                    })
                    .map(name)
                    .collect();
                let label = options::key_label(&gui.lang, &key);
                let msg = if s.waiting == Some(i) {
                    format!("§e> §f§n{label}§r§e <")
                } else if !others.is_empty() {
                    format!("§e[ §f{label}§e ]")
                } else {
                    label
                };
                let mut b = Widget::new(BIND + i as u32, Kind::Button, bx, 2 + top, 75, 20, chars(&msg));
                if !others.is_empty() {
                    b.set_tooltip(gui, &duplicate_tooltip(&gui.lang, &others));
                }
                b.in_list = true;
                widgets.push(b);
                let mut r = Widget::button(RESET + i as u32, rx, 2 + top, 50, &t("controls.reset"));
                r.active = !o.is_default(&format!("key_{}", KEYS[i].0));
                r.in_list = true;
                widgets.push(r);
                top += 20;
            }
            l.content = top + 4;
            list = Some(l);
            let all_default = KEYS.iter().all(|k| o.is_default(&format!("key_{}", k.0)));
            let x0 = (w - 308) / 2;
            let mut ra = Widget::button(RESET_ALL, x0, h - 26, 150, &t("controls.resetAll"));
            ra.active = !all_default;
            widgets.push(ra);
            widgets.push(done(x0 + 158, 150));
        }
        Id::Language => {
            // Header of 36 (title, search 200 × 15), footer of 53 (§ 3.11).
            let mut field = TextField::new(chars(&format!("§7§o{}", t("gui.language.search"))));
            field.replace(search.chars().collect(), usize::MAX);
            widgets.push(Widget::new(SEARCH, Kind::Field(Box::new(field)), w / 2 - 100, 17, 200, 15, Vec::new()));
            let mut l = List::new(0, 36, w, h - 36 - 53, 270, 18);
            let needle = search.to_lowercase();
            let found = langs.iter().filter(|lg| {
                needle.is_empty()
                    || lg.name.to_lowercase().contains(&needle)
                    || lg.region.to_lowercase().contains(&needle)
            });
            s.shown.clear();
            let mut top = 0;
            for lg in found {
                l.entries.push(Entry { top, h: 18, label: chars(&format!("{} ({})", lg.name, lg.region)) });
                s.shown.push(lg.code.clone());
                top += 18;
            }
            l.content = top + 4;
            l.selected = language_row(&s.shown, langs, s.lang_pick.as_ref(), o.s("lang"));
            if let Some(sel) = l.selected {
                // Current language centred when opened.
                l.set_scroll(f64::from(2 + 18 * sel as i32 + 9 - l.h / 2));
            }
            list = Some(l);
            let x0 = (w - 308) / 2;
            widgets.push(Widget::button(FONT, x0, h - 28, 150, &t("options.font")));
            let mut d = done(x0 + 158, 150);
            d.y = h - 28;
            widgets.push(d);
        }
        id => {
            // Generic sub-screen (§ 3.3): list with row width 310, entries of 25.
            let mut l = List::new(0, 33, w, h - 66, 310, 25);
            l.row_margin = Some((2, 3));
            let mut top = 0;
            let (x0, x1) = (w / 2 - 155, w / 2 + 5);
            let mut first = true;
            for row in rows(id, o) {
                let mut add = |opt: Opt, x: i32, y: i32, ww: i32, s: &mut Screen| {
                    s.opts.push(opt);
                    let wid = OPT_BASE + s.opts.len() as u32 - 1;
                    let mut wd = opt_widget(gui, o, &opt, wid, x, y, ww, s.max_scale);
                    wd.in_list = true;
                    widgets.push(wd);
                };
                let (y, height) = row_layout(&row, top, first);
                l.rows.push((2 + top, height));
                match row {
                    Row::Header(k) => {
                        let mut tw = Widget::new(0, Kind::Title, x0, y, 310, 17, chars(&t(k)));
                        tw.in_list = true;
                        widgets.push(tw);
                    }
                    Row::Big(opt) => add(opt, x0, y, 310, s),
                    Row::Pair(a, b) => {
                        add(a, x0, y, 150, s);
                        if let Some(b) = b {
                            add(b, x1, y, 150, s);
                        }
                    }
                }
                top += height;
                first = false;
            }
            l.content = top + 4;
            list = Some(l);
            if id == Id::Accessibility {
                let x = (w - 308) / 2;
                widgets.push(Widget::button(ACCESSIBILITY_GUIDE, x, h - 26, 150, &t("options.accessibility.link")));
                widgets.push(done(x + 158, 150));
            } else {
                widgets.push(done((w - 200) / 2, 200));
            }
        }
    }
    s.panel.widgets = widgets;
    s.panel.list = list;
    s.panel.focus = None;
    refresh_labels(s, gui, o);
}

#[cfg(test)]
#[path = "tests_ecarts_m36.rs"]
mod tests_ecarts_m36;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_int_mapping_round_trips() {
        for n in 2..=32 {
            let p = int_pos(n, 2, 32);
            assert_eq!(pos_int(p, 2, 32), n, "{n}");
        }
        assert_eq!(pos_int(1.0, 2, 32), 32);
        assert_eq!(pos_int(0.0, 2, 32), 2);
    }

    #[test]
    fn slider_values() {
        let o = Options::default();
        assert_eq!(pos_value("chatDelay", int_pos(3, 0, 60)), Val::F(0.3));
        assert_eq!(pos_value("maxFps", 1.0), Val::I(260));
        assert_eq!(pos_value("fov", 0.0), Val::F(-1.0));
        assert_eq!(pos_value("graphicsPreset", 0.5), Val::S("fabulous".into()));
        assert_eq!(slider_pos("mouseWheelSensitivity", &o), 200.5 / 301.0);
        assert_eq!(slider_pos("gamma", &o), 0.5);
    }

    /// Resources replaced under an open language screen: its title is that of the new texts, the
    /// language chosen before stays chosen though the new list holds it elsewhere, and "Done" writes
    /// it; before, the old texts stayed and the index picked another language of the new list.
    #[test]
    fn reloaded_resources_lay_the_language_screen_out_again() {
        use crate::gui::tests_opt;
        let Some(e) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        gui.begin(tests_opt::W, tests_opt::H);
        let lang = |&c: &&str| Language { code: c.into(), name: c.into(), region: c.into(), bidirectional: false };
        let langs = |codes: &[&str]| codes.iter().map(lang).collect::<Vec<_>>();
        let mut o = Options::default();
        let mut menus = Menus::new(langs(&["de_de", "en_us", "fr_fr"]));
        menus.open(Id::Language, false);
        menus.layout(&gui, &o);
        let list = |m: &mut Menus| m.stack.last_mut().expect("screen").panel.list.take().expect("list");
        let mut l = list(&mut menus);
        assert_eq!(l.selected, Some(1), "current language");
        l.selected = Some(2);
        menus.stack[0].panel.list = Some(l);
        gui.lang = std::sync::Arc::new(rc_text::Lang::load(br#"{"options.language.title":"Langue"}"#, None, None));
        menus.resources_replaced(langs(&["en_us", "fr_fr", "ja_jp"]));
        menus.layout(&gui, &o);
        assert!(menus.stack[0].title == chars("Langue"), "title of the new texts");
        let mut actions = Vec::new();
        menus.pop(&mut o, &mut actions);
        assert_eq!(o.s("lang"), "fr_fr");
        assert!(actions.iter().any(|a| matches!(a, Action::Language(code) if code == "fr_fr")));
    }

    /// Darkness pulsing: like the field-of-view effects, the slider position is the square root
    /// of the value.
    #[test]
    fn darkness_slider_is_squared() {
        assert_eq!(pos_value("darknessEffectScale", 0.5), Val::F(0.25));
        let mut o = Options::default();
        o.set("darknessEffectScale", Val::F(0.25));
        assert_eq!(slider_pos("darknessEffectScale", &o), 0.5);
        assert_eq!(slider_steps("darknessEffectScale"), 0, "continuous");
    }

    /// Labels written like the game's option definitions.
    #[test]
    fn slider_labels_follow_the_game() {
        let lang = rc_text::Lang::load(
            br#"{"options.generic_value":"%s: %s","options.percent_value":"%s: %s%%","options.off":"OFF",
            "options.off.composed":"%s: disabled","options.value":"%s ticks",
            "options.darknessEffectScale":"Darkness","options.glintSpeed":"Glint Speed",
            "options.glintStrength":"Glint Strength","options.damageTiltStrength":"Tilt",
            "options.screenEffectScale":"Distortion","options.mipmapLevels":"Mipmap",
            "options.chat.scale":"Chat Scale","options.sprintWindow":"Sprint Window",
            "options.accessibility.menu_background_blurriness":"Blur",
            "options.gamma":"Brightness","options.gamma.min":"Moody","options.gamma.default":"Default",
            "options.gamma.max":"Bright","options.chunkFade.none":"Chunk Fade: None",
            "options.chunkFade.seconds":"Chunk Fade: %s second(s)","options.chat.delay":"Chat Delay: %s seconds",
            "options.fov":"FOV","options.fov.min":"Normal","options.mouseWheelSensitivity":"Scroll"}"#,
            None,
            None,
        );
        let l = |key: &str, name: &str, v: Val| slider_label(&lang, key, name, &v);
        // OFF at exactly 0 for every percentage-or-off scale, percentage otherwise.
        for (key, shown) in [
            ("darknessEffectScale", "Darkness"),
            ("glintSpeed", "Glint Speed"),
            ("glintStrength", "Glint Strength"),
            ("damageTiltStrength", "Tilt"),
            ("screenEffectScale", "Distortion"),
        ] {
            let name = format!("options.{key}");
            assert_eq!(l(key, &name, Val::F(0.0)), format!("{shown}: OFF"));
            assert_eq!(l(key, &name, Val::F(0.505)), format!("{shown}: 50%"));
        }
        // Name and OFF in one key for the mipmaps and the chat scale, the plain OFF for the others.
        assert_eq!(l("mipmapLevels", "options.mipmapLevels", Val::I(0)), "Mipmap: disabled");
        assert_eq!(l("mipmapLevels", "options.mipmapLevels", Val::I(2)), "Mipmap: 2");
        assert_eq!(l("chatScale", "options.chat.scale", Val::F(0.0)), "Chat Scale: disabled");
        let blur = "options.accessibility.menu_background_blurriness";
        assert_eq!(l("menuBackgroundBlurriness", blur, Val::I(0)), "Blur: OFF");
        assert_eq!(l("sprintWindow", "options.sprintWindow", Val::I(0)), "Sprint Window: OFF");
        assert_eq!(l("sprintWindow", "options.sprintWindow", Val::I(3)), "Sprint Window: 3 ticks");
        // Brightness: truncated percentage without a percent sign, names at 0, 50 and 100.
        let gamma = |f: f64| l("gamma", "options.gamma", Val::F(f));
        assert_eq!(gamma(0.3), "Brightness: 30");
        assert_eq!(gamma(0.999), "Brightness: 99");
        assert_eq!(gamma(0.009), "Brightness: Moody");
        assert_eq!(gamma(0.505), "Brightness: Default");
        assert_eq!(gamma(1.0), "Brightness: Bright");
        // Fixed decimals rounded half up on the shortest digits, like Java's formatter.
        let fade = |f: f64| l("chunkSectionFadeInTime", "options.chunkFade", Val::F(f));
        assert_eq!(fade(0.75), "Chunk Fade: 0.75 second(s)");
        assert_eq!(fade(1.0), "Chunk Fade: 1.00 second(s)");
        assert_eq!(fade(0.5), "Chunk Fade: 0.50 second(s)");
        assert_eq!(fade(0.125), "Chunk Fade: 0.13 second(s)");
        assert_eq!(fade(0.0), "Chunk Fade: None");
        let delay = |f: f64| l("chatDelay", "options.chat.delay_instant", Val::F(f));
        assert_eq!(delay(1.0), "Chat Delay: 1.0 seconds");
        assert_eq!(delay(0.25), "Chat Delay: 0.3 seconds");
        assert_eq!(l("mouseWheelSensitivity", "options.mouseWheelSensitivity", Val::F(1.005)), "Scroll: 1.01");
        // Field of view decoded by truncation: 70.5° is 70 (Normal).
        assert_eq!(l("fov", "options.fov", Val::F(0.0125)), "FOV: Normal");
        assert_eq!(l("fov", "options.fov", Val::F(0.25)), "FOV: 80");
    }

    /// Section titles sit in the entry content (2 px below the entry, like the options) under their
    /// margin.
    #[test]
    fn section_titles_sit_in_the_entry_content() {
        let (mut top, mut first, mut ys) = (0, true, Vec::new());
        for row in &rows(Id::Video, &Options::default()) {
            let (y, h) = row_layout(row, top, first);
            ys.push((matches!(row, Row::Header(_)), y));
            top += h;
            first = false;
        }
        assert_eq!(&ys[..2], &[(true, 4), (false, 22)], "first title, then its first row");
        let i = ys.iter().skip(1).position(|r| r.0).expect("second title") + 1;
        assert_eq!(ys[i].1, ys[i - 1].1 + 25 + 18, "18 px margin below the previous row");
        assert_eq!(ys[i + 1].1, ys[i].1 + 18, "options under the title");
    }

    /// Pause friends button: message and tooltip of the game, active; in demo inactive without
    /// a tooltip.
    #[test]
    fn friends_button_follows_availability() {
        struct Fixed;
        impl rc_text::Metrics for Fixed {
            fn advance(&self, _font: &str, _c: char) -> (f32, f32) {
                (6.0, 1.0)
            }
        }
        let t = |k: &str| k.to_owned();
        let text = |l: &[StyledChar]| l.iter().map(|s| s.c).collect::<String>();
        let on = friends_button(&Fixed, &t, 6, (10, 20), true);
        assert_eq!((on.id, on.x, on.y, on.active), (6, 10, 20, true));
        assert_eq!(text(&on.msg), "gui.friends.open");
        assert_eq!(on.tooltip.iter().map(|l| text(l)).collect::<String>(), "gui.friends.open.tooltip");
        let off = friends_button(&Fixed, &t, 6, (10, 20), false);
        assert_eq!((off.active, text(&off.msg)), (false, "gui.friends.open".to_owned()));
        assert!(off.tooltip.is_empty(), "no tooltip in demo");
    }

    /// Accessibility: "High Contrast" is a real ON / OFF switch of `highContrast` (it was an
    /// inactive button), not a quality setting (the preset stays).
    #[test]
    fn high_contrast_is_a_switch() {
        let o = Options::default();
        let found = rows(Id::Accessibility, &o).into_iter().any(|r| match r {
            Row::Pair(a, b) => [Some(a), b].contains(&Some(Opt::Bool(HIGH_CONTRAST, HIGH_CONTRAST_LABEL))),
            _ => false,
        });
        assert!(found, "High Contrast switch in the accessibility rows");
        let mut o = Options::default();
        cycle(&mut o, &Opt::Bool(HIGH_CONTRAST, HIGH_CONTRAST_LABEL), 1, 3);
        assert!(o.b(HIGH_CONTRAST));
        assert_ne!(o.s("graphicsPreset"), "custom");
    }

    /// "Rotate with Minecart" switches its option (off by default) instead of being a dead button.
    #[test]
    fn rotate_with_minecart_is_a_switch() {
        let mut o = Options::default();
        let found = rows(Id::Accessibility, &o).into_iter().any(|r| match r {
            Row::Pair(a, b) => [Some(a), b].contains(&Some(ROTATE_WITH_MINECART)),
            _ => false,
        });
        assert!(found && !o.b("rotateWithMinecart"));
        cycle(&mut o, &ROTATE_WITH_MINECART, 1, 3);
        assert!(o.b("rotateWithMinecart"));
    }

    fn lang(code: &str) -> Language {
        Language { code: code.into(), name: code.into(), region: String::new(), bidirectional: false }
    }

    /// A language picked but not confirmed survives a rebuild (resize, return from the font screen);
    /// before any pick the saved language is the one highlighted; a filter that clears the pick
    /// leaves nothing highlighted.
    #[test]
    fn language_pick_survives_rebuilds() {
        let langs = [lang("de_de"), lang("en_us"), lang("fr_fr")];
        let shown = ["de_de", "en_us", "fr_fr"].map(str::to_owned);
        assert_eq!(language_row(&shown, &langs, None, "en_us"), Some(1));
        // The player clicks fr_fr (row 2); the screen is rebuilt: the pick is read back, not "en_us".
        let pick = Some(Some("fr_fr".to_owned()));
        assert_eq!(language_row(&shown, &langs, pick.as_ref(), "en_us"), Some(2));
        // Filtered list without the pick: nothing highlighted, and the saved language is not
        // put back in its place.
        assert_eq!(language_row(&shown[..2], &langs, pick.as_ref(), "en_us"), None);
        assert_eq!(language_row(&shown, &langs, Some(&None), "en_us"), None);
        // The pick's language left with its pack: the saved one.
        assert_eq!(language_row(&shown[..2], &langs[..2], pick.as_ref(), "en_us"), Some(1));
    }

    /// A render distance chosen on the slider and not yet applied, then the preset slider: the
    /// preset's distance wins and the old deferred value is dropped (it used to come back 600 ms
    /// later and turn the preset into Custom). A deferred value for an option the preset does not
    /// move stays.
    #[test]
    fn preset_cancels_deferred_values_it_replaces() {
        let mut o = Options::default();
        o.set("graphicsPreset", Val::S("fancy".into()));
        o.apply_preset();
        assert_eq!(o.i("renderDistance"), 16);
        // The keys as the video screen shows them: all sliders.
        let sliders: Vec<&'static str> = rows(Id::Video, &o)
            .into_iter()
            .flat_map(|r| match r {
                Row::Big(a) => [Some(a), None],
                Row::Pair(a, b) => [Some(a), b],
                _ => [None, None],
            })
            .filter_map(|o| match o {
                Some(Opt::Slider(key, _)) => Some(key),
                _ => None,
            })
            .collect();
        let key = |k: &str| *sliders.iter().find(|s| **s == k).expect("slider of the video screen");
        let (preset, render, simulation) = (key("graphicsPreset"), key("renderDistance"), key("simulationDistance"));
        let mut menus = Menus::default();
        menus.open(Id::Video, false);
        let s = menus.stack.last_mut().expect("video screen");
        let mut out = Vec::new();

        set_slider(s, &mut o, render, Val::I(24), &mut out);
        set_slider(s, &mut o, simulation, Val::I(20), &mut out);
        assert_eq!((s.pending.len(), o.i("renderDistance")), (2, 16), "both deferred");
        // Handle dragged to the left end: fast.
        set_slider(s, &mut o, preset, pos_value(preset, 0.0), &mut out);
        apply_pending(s, &mut o, true);
        assert_eq!((o.s("graphicsPreset"), o.i("renderDistance"), o.i("simulationDistance")), ("fast", 8, 6));

        // Fancy -> fabulous keeps the simulation distance at 12: its deferred value stays, and
        // applies on time; the render distance (16 -> 32) loses its own.
        set_slider(s, &mut o, preset, Val::S("fancy".into()), &mut out);
        set_slider(s, &mut o, simulation, Val::I(20), &mut out);
        set_slider(s, &mut o, render, Val::I(24), &mut out);
        set_slider(s, &mut o, preset, Val::S("fabulous".into()), &mut out);
        assert_eq!(s.pending.iter().map(|p| p.0).collect::<Vec<_>>(), ["simulationDistance"]);
        apply_pending(s, &mut o, true);
        assert_eq!((o.s("graphicsPreset"), o.i("renderDistance"), o.i("simulationDistance")), ("custom", 32, 20));
    }

    #[test]
    fn quality_change_switches_preset_to_custom() {
        let mut o = Options::default();
        set_quality(&mut o, "renderDistance", Val::I(20));
        assert_eq!(o.s("graphicsPreset"), "custom");
        set_quality(&mut o, "graphicsPreset", Val::S("fast".into()));
        assert_eq!((o.s("graphicsPreset"), o.i("renderDistance")), ("fast", 8));
        cycle(&mut o, &Opt::Choice("particles", "", &[("0", ""), ("1", ""), ("2", "")]), 1, 3);
        assert_eq!((o.i("particles"), o.s("graphicsPreset")), (2, "custom"));
    }

    /// Default filtering (not anisotropic): the row is still the slider with its value, not an
    /// inactive button showing the raw setting name.
    #[test]
    fn anisotropy_row_is_a_slider_with_its_value() {
        let lang = rc_text::Lang::load(
            br#"{"options.maxAnisotropy":"Max Anisotropy","options.generic_value":"%s: %s","options.multiplier":"%sx"}"#,
            None,
            None,
        );
        let o = Options::default();
        assert_ne!(o.i("textureFiltering"), 2);
        let row = rows(Id::Video, &o)
            .into_iter()
            .flat_map(|r| match r {
                Row::Pair(a, b) => vec![Some(a), b],
                Row::Big(a) => vec![Some(a)],
                Row::Header(_) => Vec::new(),
            })
            .flatten()
            .find(|opt| matches!(opt, Opt::Slider(MAX_ANISOTROPY, _) | Opt::Off(MAX_ANISOTROPY)))
            .expect("anisotropy row");
        assert_eq!(row, Opt::Slider(MAX_ANISOTROPY, "options.maxAnisotropy"));
        assert_eq!(opt_label(&lang, &o, &row, None, 4), "Max Anisotropy: 4x");
    }

    /// Ctrl+wheel on the video screen: automatic counts as max + 1, stays within 1..=max.
    #[test]
    fn ctrl_wheel_steps_the_interface_scale() {
        assert_eq!(wheel_scale(0, 4, -1.0), Some(4), "automatic, down: the maximum");
        assert_eq!(wheel_scale(0, 4, 1.0), None, "automatic, up: nothing");
        assert_eq!(wheel_scale(3, 4, 1.0), Some(4));
        assert_eq!(wheel_scale(4, 4, 1.0), None);
        assert_eq!(wheel_scale(1, 4, -1.0), None, "never to automatic");
        assert_eq!(wheel_scale(2, 4, -3.0), Some(1), "one step per notch, whatever its size");
        assert_eq!(wheel_scale(6, 4, -1.0), None, "stored scale above the maximum");
        assert_eq!(wheel_scale(2, 4, 0.0), Some(2), "no vertical motion: same value");
    }

    /// Duplicated keys: the other actions are listed on one line, separated by commas.
    #[test]
    fn duplicate_key_tooltip_lists_with_commas() {
        let lang = rc_text::Lang::load(br#"{"controls.keybinds.duplicateKeybinds":"Also used for:\n%s"}"#, None, None);
        let names = ["Attack/Destroy".to_owned(), "Pick Block".to_owned()];
        assert_eq!(duplicate_tooltip(&lang, &names), "Also used for:\nAttack/Destroy, Pick Block");
    }

    #[test]
    fn language_list_from_pack_metadata() {
        let game: &[u8] =
            br#"{"language":{"fr_fr":{"name":"Fran\u00e7ais","region":"France"},"en_us":{"name":"English","region":"US"}}}"#;
        let l = languages_of_stack([game]);
        assert_eq!(l.len(), 2);
        assert_eq!((l[1].code.as_str(), l[1].name.as_str()), ("fr_fr", "Français"));
    }

    /// Packs add languages, never redefine one the game (or a lower pack) declared; one malformed
    /// entry voids that pack's whole section, like the game's reader; the direction defaults to
    /// left to right.
    #[test]
    fn pack_languages_add_to_the_game_list() {
        let game: &[u8] = br#"{"language":{"en_us":{"name":"English","region":"US"}}}"#;
        let low: &[u8] = br#"{"language":{"en_us":{"name":"Other","region":"X"},"qya_aa":{"name":"Quenya","region":"Arda","bidirectional":true}}}"#;
        let high: &[u8] = br#"{"language":{"qya_aa":{"name":"Late","region":"Y"},"tlh_aa":{"name":"Klingon","region":"Kronos"}}}"#;
        let broken: &[u8] = br#"{"language":{"zz_zz":{"name":"Z","region":"Z"},"yy_yy":{"name":"","region":"Y"}}}"#;
        let l = languages_of_stack([game, low, high, broken]);
        let seen: Vec<(&str, &str, bool)> =
            l.iter().map(|l| (l.code.as_str(), l.name.as_str(), l.bidirectional)).collect();
        assert_eq!(seen, [("en_us", "English", false), ("qya_aa", "Quenya", true), ("tlh_aa", "Klingon", false)]);
    }
}
