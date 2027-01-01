//! Player settings and the `options.txt` file (`docs/specs/option-menus.md` § 3–4): table
//! of the options in the game's write order, tolerant reading, exact writing (data version,
//! JSON of typed values, raw fields), graphics presets, client information.

use hashbrown::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use rc_packets::play::ClientInformation;
use winit::keyboard::KeyCode;

/// Data version written at the head of the file.
pub use rc_data::game::DATA_VERSION;

/// Type of an option and its form in the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ty {
    /// JSON boolean.
    Bool,
    /// JSON integer in `[min, max]`.
    Int(i32, i32),
    /// JSON real in `[min, max]` (unit ones: `true` / `false` accepted on read).
    Real(f64, f64),
    /// JSON string among a list.
    Enum(&'static [&'static str]),
    /// Free JSON string.
    Str,
    /// Clouds: `"true"`, `"fast"`, `"false"` (JSON booleans accepted on read).
    Clouds,
    /// Raw fields: text, boolean (only an exact `true` is true), integer, JSON list.
    RawStr,
    RawBool,
    RawInt,
    RawList,
}

/// Value of an option.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    B(bool),
    I(i32),
    F(f64),
    S(String),
    L(Vec<String>),
}

/// Constant default of an option.
#[derive(Debug, Clone, Copy)]
enum D {
    B(bool),
    I(i32),
    F(f64),
    S(&'static str),
    L,
    /// True if the system language is Japanese.
    Japanese,
}

impl D {
    fn val(self) -> Val {
        match self {
            D::B(b) => Val::B(b),
            D::I(i) => Val::I(i),
            D::F(f) => Val::F(f),
            D::S(s) => Val::S(s.to_owned()),
            D::L => Val::L(Vec::new()),
            // System language Japanese (Windows, macOS and elsewhere: `syslocale.rs`).
            D::Japanese => Val::B(crate::syslocale::japanese()),
        }
    }
}

const UNIT: Ty = Ty::Real(0.0, 1.0);
const PRESETS: &[&str] = &["fast", "fancy", "fabulous", "custom"];

use D::{B, F, I, S};
use Ty::{Bool, Enum, Int, Real};

/// Typed then raw options, in write order (§ 4.3, groups 1 and 2).
const DEFS: &[(&str, Ty, D)] = &[
    ("ao", Bool, B(true)),
    ("biomeBlendRadius", Int(0, 7), I(2)),
    ("chunkSectionFadeInTime", Real(0.0, 2.0), F(0.75)),
    ("cutoutLeaves", Bool, B(true)),
    ("enableVsync", Bool, B(true)),
    ("entityDistanceScaling", Real(0.5, 5.0), F(1.0)),
    ("entityShadows", Bool, B(true)),
    ("forceUnicodeFont", Bool, B(false)),
    ("japaneseGlyphVariants", Bool, D::Japanese),
    ("fov", Real(-1.0, 1.0), F(0.0)),
    ("fovEffectScale", UNIT, F(1.0)),
    ("darknessEffectScale", UNIT, F(1.0)),
    ("glintSpeed", UNIT, F(0.5)),
    ("glintStrength", UNIT, F(0.75)),
    ("preferredGraphicsBackend", Enum(&["default", "opengl", "vulkan"]), S("default")),
    // Kept for the official game sharing the file; without effect here, so not on the video screen.
    ("preferDXGIPresent", Bool, B(false)),
    ("graphicsPreset", Enum(PRESETS), S("fancy")),
    ("prioritizeChunkUpdates", Int(0, 2), I(0)),
    ("fullscreen", Bool, B(false)),
    ("exclusiveFullscreen", Bool, B(false)),
    ("macFullscreenMenuVisibility", Bool, B(false)),
    ("gamma", UNIT, F(0.5)),
    ("guiScale", Int(0, i32::MAX - 1), I(0)),
    ("debugGuiScale", Int(-1, i32::MAX - 1), I(0)),
    ("maxAnisotropyBit", Int(1, 3), I(2)),
    ("textureFiltering", Int(0, 2), I(0)),
    ("maxFps", Int(10, 260), I(120)),
    ("improvedFog", Bool, B(true)),
    ("improvedTransparency", Bool, B(false)),
    ("inactivityFpsLimit", Enum(&["minimized", "afk"]), S("afk")),
    ("mipmapLevels", Int(0, 4), I(4)),
    ("narrator", Int(0, 3), I(0)),
    ("particles", Int(0, 2), I(0)),
    ("reducedDebugInfo", Bool, B(false)),
    ("renderClouds", Ty::Clouds, S("true")),
    ("cloudRange", Int(2, 128), I(128)),
    ("renderDistance", Int(2, 32), I(12)),
    ("simulationDistance", Int(5, 32), I(12)),
    ("screenEffectScale", UNIT, F(1.0)),
    ("soundDevice", Ty::Str, S("")),
    ("vignette", Bool, B(true)),
    ("weatherRadius", Int(3, 10), I(10)),
    ("autoJump", Bool, B(false)),
    ("rotateWithMinecart", Bool, B(false)),
    ("operatorItemsTab", Bool, B(false)),
    ("autoSuggestions", Bool, B(true)),
    ("chatColors", Bool, B(true)),
    ("chatLinks", Bool, B(true)),
    ("chatLinksPrompt", Bool, B(true)),
    ("discrete_mouse_scroll", Bool, B(false)),
    ("invertXMouse", Bool, B(false)),
    ("invertYMouse", Bool, B(false)),
    ("realmsNotifications", Bool, B(true)),
    ("showSubtitles", Bool, B(false)),
    ("directionalAudio", Bool, B(false)),
    ("bobView", Bool, B(true)),
    ("toggleCrouch", Bool, B(false)),
    ("toggleSprint", Bool, B(false)),
    ("toggleAttack", Bool, B(false)),
    ("toggleUse", Bool, B(false)),
    ("sprintWindow", Int(0, 10), I(7)),
    ("darkMojangStudiosBackground", Bool, B(false)),
    ("hideLightningFlashes", Bool, B(false)),
    ("hideSplashTexts", Bool, B(false)),
    ("mouseSensitivity", UNIT, F(0.5)),
    ("damageTiltStrength", UNIT, F(1.0)),
    ("highContrast", Bool, B(false)),
    ("highContrastBlockOutline", Bool, B(false)),
    ("narratorHotkey", Bool, B(true)),
    ("resourcePacks", Ty::RawList, D::L),
    ("incompatibleResourcePacks", Ty::RawList, D::L),
    ("lastServer", Ty::RawStr, S("")),
    ("lang", Ty::RawStr, S("en_us")),
    ("chatVisibility", Int(0, 2), I(0)),
    ("chatOpacity", UNIT, F(1.0)),
    ("chatLineSpacing", UNIT, F(0.0)),
    ("textBackgroundOpacity", UNIT, F(0.5)),
    ("backgroundForChatOnly", Bool, B(true)),
    ("hideServerAddress", Ty::RawBool, B(false)),
    ("advancedItemTooltips", Ty::RawBool, B(false)),
    ("pauseOnLostFocus", Ty::RawBool, B(true)),
    ("overrideWidth", Ty::RawInt, I(0)),
    ("overrideHeight", Ty::RawInt, I(0)),
    ("chatHeightFocused", UNIT, F(1.0)),
    ("chatDelay", Real(0.0, 6.0), F(0.0)),
    ("chatHeightUnfocused", UNIT, F(0.4375)),
    ("chatScale", UNIT, F(1.0)),
    ("chatWidth", UNIT, F(1.0)),
    ("notificationDisplayTime", Real(0.5, 10.0), F(1.0)),
    ("useNativeTransport", Ty::RawBool, B(true)),
    ("mainHand", Enum(&["left", "right"]), S("right")),
    ("attackIndicator", Int(0, 2), I(1)),
    ("tutorialStep", Ty::RawStr, S("movement")),
    ("mouseWheelSensitivity", Real(0.01, 10.0), F(1.0)),
    ("allowCursorChanges", Bool, B(true)),
    ("quitShortcuts", Bool, B(true)),
    ("ctrlClickEmulatesRightClick", Bool, B(false)),
    ("glDebugVerbosity", Ty::RawInt, I(1)),
    ("skipMultiplayerWarning", Ty::RawBool, B(false)),
    ("hideMatchedNames", Bool, B(true)),
    ("joinedFirstServer", Ty::RawBool, B(false)),
    ("syncChunkWrites", Ty::RawBool, B(true)),
    ("showAutosaveIndicator", Bool, B(true)),
    ("allowServerListing", Bool, B(true)),
    ("inGameNotification", Bool, B(false)),
    ("sharePresence", Enum(&["none", "limited", "all"]), S("all")),
    ("onlyShowSecureChat", Bool, B(false)),
    ("saveChatDrafts", Bool, B(false)),
    ("panoramaScrollSpeed", UNIT, F(1.0)),
    ("telemetryOptInExtra", Ty::RawBool, B(false)),
    ("onboardAccessibility", Ty::RawBool, B(true)),
    ("menuBackgroundBlurriness", Int(0, 10), I(5)),
    ("startedCleanly", Ty::RawBool, B(true)),
    ("musicToast", Enum(&["never", "pause", "pause_and_toast"]), S("never")),
    ("musicFrequency", Enum(&["DEFAULT", "FREQUENT", "CONSTANT"]), S("DEFAULT")),
    // Specific to Rustcraft (no Microsoft account): last offline username used.
    ("lastUsername", Ty::RawStr, S("")),
    // Exclusive fullscreen mode (the game's JSON); written only if chosen.
    ("fullscreenResolution", Ty::RawStr, S("")),
];

/// Category of a key binding (order of the key list, § 3.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cat {
    Movement,
    Misc,
    Multiplayer,
    Gameplay,
    Inventory,
    Creative,
    Spectator,
    Debug,
}

impl Cat {
    pub fn key(self) -> &'static str {
        [
            "key.category.minecraft.movement",
            "key.category.minecraft.misc",
            "key.category.minecraft.multiplayer",
            "key.category.minecraft.gameplay",
            "key.category.minecraft.inventory",
            "key.category.minecraft.creative",
            "key.category.minecraft.spectator",
            "key.category.minecraft.debug",
        ][self as usize]
    }
}

/// Bindings in write order: name, default key, category, order.
pub const KEYS: &[(&str, &str, Cat, i32)] = &[
    ("key.attack", "key.mouse.left", Cat::Gameplay, 0),
    ("key.use", "key.mouse.right", Cat::Gameplay, 0),
    ("key.forward", "key.keyboard.w", Cat::Movement, 0),
    ("key.left", "key.keyboard.a", Cat::Movement, 0),
    ("key.back", "key.keyboard.s", Cat::Movement, 0),
    ("key.right", "key.keyboard.d", Cat::Movement, 0),
    ("key.jump", "key.keyboard.space", Cat::Movement, 0),
    ("key.sneak", "key.keyboard.left.shift", Cat::Movement, 0),
    ("key.sprint", "key.keyboard.left.control", Cat::Movement, 0),
    ("key.drop", "key.keyboard.q", Cat::Inventory, 0),
    ("key.inventory", "key.keyboard.e", Cat::Inventory, 0),
    ("key.chat", "key.keyboard.t", Cat::Multiplayer, 0),
    ("key.playerlist", "key.keyboard.tab", Cat::Multiplayer, 0),
    ("key.pickItem", "key.mouse.middle", Cat::Gameplay, 0),
    ("key.command", "key.keyboard.slash", Cat::Multiplayer, 0),
    ("key.friends", "key.keyboard.o", Cat::Multiplayer, 0),
    ("key.otherPlayers", "key.keyboard.p", Cat::Multiplayer, 0),
    ("key.toggleGui", "key.keyboard.f1", Cat::Misc, 0),
    ("key.toggleSpectatorShaderEffects", "key.keyboard.f4", Cat::Misc, 0),
    ("key.screenshot", "key.keyboard.f2", Cat::Misc, 0),
    ("key.togglePerspective", "key.keyboard.f5", Cat::Misc, 0),
    ("key.smoothCamera", "key.keyboard.unknown", Cat::Misc, 0),
    ("key.fullscreen", "key.keyboard.f11", Cat::Misc, 0),
    ("key.spectatorOutlines", "key.keyboard.unknown", Cat::Spectator, 0),
    ("key.spectatorHotbar", "key.mouse.middle", Cat::Spectator, 0),
    ("key.swapOffhand", "key.keyboard.f", Cat::Inventory, 0),
    ("key.repeatRecipeOrTrade", "key.keyboard.r", Cat::Inventory, 0),
    ("key.saveToolbarActivator", "key.keyboard.c", Cat::Creative, 0),
    ("key.loadToolbarActivator", "key.keyboard.x", Cat::Creative, 0),
    ("key.advancements", "key.keyboard.l", Cat::Misc, 0),
    ("key.quickActions", "key.keyboard.g", Cat::Misc, 0),
    ("key.debug.overlay", "key.keyboard.f3", Cat::Debug, -2),
    ("key.debug.modifier", "key.keyboard.f3", Cat::Debug, -1),
    ("key.hotbar.1", "key.keyboard.1", Cat::Inventory, 0),
    ("key.hotbar.2", "key.keyboard.2", Cat::Inventory, 0),
    ("key.hotbar.3", "key.keyboard.3", Cat::Inventory, 0),
    ("key.hotbar.4", "key.keyboard.4", Cat::Inventory, 0),
    ("key.hotbar.5", "key.keyboard.5", Cat::Inventory, 0),
    ("key.hotbar.6", "key.keyboard.6", Cat::Inventory, 0),
    ("key.hotbar.7", "key.keyboard.7", Cat::Inventory, 0),
    ("key.hotbar.8", "key.keyboard.8", Cat::Inventory, 0),
    ("key.hotbar.9", "key.keyboard.9", Cat::Inventory, 0),
    ("key.debug.reloadChunk", "key.keyboard.a", Cat::Debug, 0),
    ("key.debug.showHitboxes", "key.keyboard.b", Cat::Debug, 0),
    ("key.debug.clearChat", "key.keyboard.d", Cat::Debug, 0),
    ("key.debug.crash", "key.keyboard.c", Cat::Debug, 0),
    ("key.debug.showChunkBorders", "key.keyboard.g", Cat::Debug, 0),
    ("key.debug.showAdvancedTooltips", "key.keyboard.h", Cat::Debug, 0),
    ("key.debug.copyRecreateCommand", "key.keyboard.i", Cat::Debug, 0),
    ("key.debug.spectate", "key.keyboard.n", Cat::Debug, 0),
    ("key.debug.switchGameMode", "key.keyboard.f4", Cat::Debug, 0),
    ("key.debug.debugOptions", "key.keyboard.f6", Cat::Debug, 0),
    ("key.debug.focusPause", "key.keyboard.p", Cat::Debug, 0),
    ("key.debug.dumpDynamicTextures", "key.keyboard.s", Cat::Debug, 0),
    ("key.debug.reloadResourcePacks", "key.keyboard.t", Cat::Debug, 0),
    ("key.debug.profiling", "key.keyboard.l", Cat::Debug, 0),
    ("key.debug.copyLocation", "key.keyboard.c", Cat::Debug, 0),
    ("key.debug.dumpVersion", "key.keyboard.v", Cat::Debug, 0),
    ("key.debug.profilingChart", "key.keyboard.1", Cat::Debug, 1),
    ("key.debug.fpsCharts", "key.keyboard.2", Cat::Debug, 2),
    ("key.debug.networkCharts", "key.keyboard.3", Cat::Debug, 3),
    ("key.debug.lightmapTexture", "key.keyboard.4", Cat::Debug, 4),
    ("key.debug.improvedTransparency", "key.keyboard.x", Cat::Debug, 0),
];

/// Sound categories, in write order.
pub const SOUND_CATEGORIES: [&str; 11] =
    ["master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice", "ui"];

/// Model parts (bit 0 … bit 6 of the mask sent to the server).
pub const MODEL_PARTS: [&str; 7] =
    ["cape", "jacket", "left_sleeve", "right_sleeve", "left_pants_leg", "right_pants_leg", "hat"];

/// "Quality" settings: changing them switches the preset to Custom (§ 3.1).
pub const QUALITY: [&str; 18] = [
    "biomeBlendRadius",
    "renderDistance",
    "prioritizeChunkUpdates",
    "simulationDistance",
    "ao",
    "renderClouds",
    "particles",
    "mipmapLevels",
    "entityShadows",
    "entityDistanceScaling",
    "menuBackgroundBlurriness",
    "cloudRange",
    "cutoutLeaves",
    "improvedFog",
    "improvedTransparency",
    "textureFiltering",
    "maxAnisotropyBit",
    "weatherRadius",
];

/// All keys: options, bindings, sound categories, model parts.
fn index() -> &'static HashMap<String, usize> {
    static INDEX: OnceLock<HashMap<String, usize>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut m = HashMap::new();
        for (i, d) in DEFS.iter().enumerate() {
            m.insert(d.0.to_owned(), i);
        }
        let mut n = DEFS.len();
        for k in KEYS {
            m.insert(format!("key_{}", k.0), n);
            n += 1;
        }
        for c in SOUND_CATEGORIES {
            m.insert(format!("soundCategory_{c}"), n);
            n += 1;
        }
        for p in MODEL_PARTS {
            m.insert(format!("modelPart_{p}"), n);
            n += 1;
        }
        m
    })
}

/// Type and default of an entry of the full table.
fn def(i: usize) -> (Ty, Val) {
    let n = DEFS.len();
    if i < n {
        return (DEFS[i].1, DEFS[i].2.val());
    }
    let i = i - n;
    if i < KEYS.len() {
        return (Ty::RawStr, Val::S(KEYS[i].1.to_owned()));
    }
    let i = i - KEYS.len();
    if i < SOUND_CATEGORIES.len() {
        return (UNIT, Val::F(1.0));
    }
    (Ty::RawBool, Val::B(true))
}

fn total() -> usize {
    DEFS.len() + KEYS.len() + SOUND_CATEGORIES.len() + MODEL_PARTS.len()
}

/// Degrees of a stored field of view: `v × 40 + 70` truncated toward zero like the game's
/// decoding (0.0125 → 70, not 71).
pub fn fov_degrees(v: f64) -> i32 {
    (v * 40.0 + 70.0) as i32
}

/// Real written like Java's double-to-text conversion: `1.0`, `0.5`, `0.20860927152317882`, `1.0E-4`.
pub fn java_double(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let a = v.abs();
    if a == 0.0 || (1e-3..1e7).contains(&a) {
        let s = format!("{v}");
        return if s.contains('.') { s } else { format!("{s}.0") };
    }
    let s = format!("{v:e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let m = if m.contains('.') { m.to_owned() } else { format!("{m}.0") };
    format!("{m}E{e}")
}

/// Tolerant decoding of a JSON value: strict JSON, otherwise bare text; empty = `""`.
fn json(text: &str) -> serde_json::Value {
    let t = text.trim();
    if t.is_empty() {
        return serde_json::Value::String(String::new());
    }
    serde_json::from_str(t).unwrap_or_else(|_| serde_json::Value::String(t.to_owned()))
}

/// Value read for a type; `None` = invalid (default kept).
fn decode(ty: Ty, text: &str) -> Option<Val> {
    use serde_json::Value as J;
    match ty {
        Ty::Bool => match json(text) {
            J::Bool(b) => Some(Val::B(b)),
            J::String(s) => s.parse().ok().map(Val::B),
            _ => None,
        },
        Ty::Int(min, max) => {
            let v = match json(text) {
                J::Number(n) => n.as_i64()?,
                J::String(s) => s.parse().ok()?,
                _ => return None,
            };
            // Decoder: [min, max + 1]; max + 1 rejected on assignment → default.
            (i64::from(min)..=i64::from(max)).contains(&v).then_some(Val::I(v as i32))
        }
        Ty::Real(min, max) => {
            // Exact reading of the number (the JSON decoder loses the last digit).
            let v = match text.trim().parse::<f64>().ok().map_or_else(|| json(text), |_| J::Null) {
                J::Null => text.trim().parse::<f64>().ok()?,
                J::Number(n) => n.as_f64()?,
                J::Bool(b) if (min, max) == (0.0, 1.0) => f64::from(u8::from(b)),
                J::String(s) => s.parse().ok()?,
                _ => return None,
            };
            (min..=max).contains(&v).then_some(Val::F(v))
        }
        Ty::Enum(values) => match json(text) {
            J::String(s) if values.contains(&s.as_str()) => Some(Val::S(s)),
            _ => None,
        },
        Ty::Str => match json(text) {
            J::String(s) => Some(Val::S(s)),
            _ => None,
        },
        Ty::Clouds => match json(text) {
            J::Bool(b) => Some(Val::S(b.to_string())),
            J::String(s) if matches!(s.as_str(), "true" | "fast" | "false") => Some(Val::S(s)),
            _ => None,
        },
        Ty::RawStr => Some(Val::S(text.to_owned())),
        Ty::RawBool => Some(Val::B(text == "true")),
        Ty::RawInt => text.trim().parse().ok().map(Val::I),
        Ty::RawList => match json(text) {
            J::Array(a) => Some(Val::L(a.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())),
            _ => None,
        },
    }
}

/// Steps of the wheel whose value reads one step lower: the logarithm falls just under the hundredth.
#[rustfmt::skip]
const WHEEL_STEPS_READ_LOWER: [i32; 32] = [
    -112, -111, -110, -109, -56, -55, -40, -30, -29, -28, -27, -23, -17, -14, -8, -7,
    -3, -1, 1, 5, 7, 12, 13, 14, 16, 24, 29, 31, 41, 44, 57, 58,
];

/// Step of a wheel sensitivity: hundredths of its decimal logarithm, rounded down like the game does.
/// On a step the last bit of the logarithm decides, and the C libraries disagree on it.
pub fn wheel_step(v: f64) -> i32 {
    let hundredths = v.log10() * 100.0;
    let nearest = hundredths.round();
    if 10f64.powf(nearest / 100.0) != v {
        return hundredths.floor() as i32;
    }
    let step = nearest as i32;
    step - i32::from(WHEEL_STEPS_READ_LOWER.contains(&step))
}

/// Value of a stepped setting brought down to a step of its slider, as each assignment does (file
/// included): quarters, twentieths, tenths, tens of images per second, hundredths of the decimal
/// logarithm for the wheel. The other settings are kept as given.
fn snap(key: &str, v: Val) -> Val {
    let steps = |v: f64, per_unit: f64| Val::F(f64::from((v * per_unit) as i32) / per_unit);
    match (key, v) {
        ("entityDistanceScaling", Val::F(v)) => steps(v, 4.0),
        ("chunkSectionFadeInTime", Val::F(v)) => steps(v, 20.0),
        ("chatDelay" | "notificationDisplayTime", Val::F(v)) => steps(v, 10.0),
        ("maxFps", Val::I(v)) => Val::I(v / 10 * 10),
        ("mouseWheelSensitivity", Val::F(v)) => Val::F(10f64.powf(f64::from(wheel_step(v)) / 100.0)),
        (_, v) => v,
    }
}

fn encode(ty: Ty, v: &Val) -> String {
    match (ty, v) {
        (Ty::RawStr, Val::S(s)) => s.clone(),
        (_, Val::B(b)) => b.to_string(),
        (_, Val::I(i)) => i.to_string(),
        (_, Val::F(f)) => java_double(*f),
        (_, Val::S(s)) => serde_json::Value::String(s.clone()).to_string(),
        (_, Val::L(l)) => serde_json::to_string(l).unwrap_or_else(|_| "[]".into()),
    }
}

/// Player settings.
#[derive(Debug, Clone)]
pub struct Options {
    vals: Vec<Val>,
    /// See [`Options::revision`].
    revision: u64,
    /// Device hint read by the Fabulous preset (not a setting, never saved): anisotropic
    /// filtering is known to misbehave on the device the official game would run on
    /// (`gpu_backend::anisotropy_has_known_issues`). False until the device exists.
    pub anisotropy_has_known_issues: bool,
}

/// A number no state of any `Options` has had yet.
fn fresh_revision() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// Same settings, whatever the path that led to them.
impl PartialEq for Options {
    fn eq(&self, other: &Self) -> bool {
        self.vals == other.vals
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            vals: (0..total()).map(|i| def(i).1).collect(),
            revision: fresh_revision(),
            anisotropy_has_known_issues: false,
        }
    }
}

impl Options {
    /// Reading the text of `options.txt` (without preset); invalid lines ignored. A file of an older
    /// data version (none written: the oldest) is brought up to date like the game does: before 5117
    /// the graphics API goes back to its default, before 5121 the key of the other players has its
    /// old name.
    pub fn parse(text: &str) -> Options {
        let mut o = Options::default();
        let version = text.lines().find_map(|l| l.strip_prefix("version:")).and_then(|v| v.trim().parse().ok());
        let version: i32 = version.unwrap_or(0);
        for line in text.lines() {
            let Some((k, v)) = line.split_once(':') else {
                if !line.trim().is_empty() {
                    eprintln!("options: line ignored '{line}'");
                }
                continue;
            };
            let k = match k {
                "preferredGraphicsBackend" if version < 5117 => continue,
                "key_key.socialInteractions" if version < 5121 => "key_key.otherPlayers",
                k => k,
            };
            let Some(&i) = index().get(k) else { continue };
            match decode(def(i).0, v) {
                Some(val) => o.vals[i] = snap(k, val),
                None => eprintln!("options: invalid value for {k}: {v}"),
            }
        }
        o
    }

    /// File in the game folder (missing: defaults), then graphics preset (§ 4.4).
    pub fn load(path: &Path) -> Options {
        let mut o = std::fs::read_to_string(path).map(|t| Options::parse(&t)).unwrap_or_default();
        o.apply_preset();
        o
    }

    /// Game startup safeguard: reads `startedCleanly`, sets it to false (the caller saves)
    /// and, if the previous startup did not complete, lifts fullscreen (setting, remembered
    /// video mode) then downgrades the preferred graphics API: Vulkan to Default (kept), Default
    /// to OpenGL (in memory only). `api_forced`: API forced by the launch, setting
    /// ignored. Returns true if the previous startup was clean.
    pub fn begin_startup(&mut self, api_forced: bool) -> bool {
        let clean = self.b("startedCleanly");
        self.set("startedCleanly", Val::B(false));
        if !clean {
            eprintln!("options: unexpected shutdown at the last startup, fullscreen reset");
            self.set("fullscreen", Val::B(false));
            self.set("fullscreenResolution", Val::S(String::new()));
            if !api_forced {
                match self.s("preferredGraphicsBackend") {
                    "vulkan" => {
                        self.set("preferredGraphicsBackend", Val::S("default".into()));
                    }
                    "default" => {
                        self.set("preferredGraphicsBackend", Val::S("opengl".into()));
                    }
                    _ => {}
                }
            }
        }
        clean
    }

    /// Complete text, exact game order (§ 4.3).
    pub fn to_text(&self) -> String {
        let mut out = format!("version:{DATA_VERSION}\n");
        let n = DEFS.len();
        let name = |i: usize| -> String {
            if i < n {
                return DEFS[i].0.to_owned();
            }
            let j = i - n;
            if j < KEYS.len() {
                return format!("key_{}", KEYS[j].0);
            }
            let j = j - KEYS.len();
            if j < SOUND_CATEGORIES.len() {
                return format!("soundCategory_{}", SOUND_CATEGORIES[j]);
            }
            format!("modelPart_{}", MODEL_PARTS[j - SOUND_CATEGORIES.len()])
        };
        for (i, v) in self.vals.iter().enumerate() {
            if i < n && DEFS[i].0 == "fullscreenResolution" && matches!(v, Val::S(s) if s.is_empty()) {
                continue;
            }
            out.push_str(&name(i));
            out.push(':');
            out.push_str(&encode(def(i).0, v));
            out.push('\n');
        }
        out
    }

    /// Full write (temporary file then rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("txt.tmp");
        std::fs::write(&tmp, self.to_text())?;
        std::fs::rename(&tmp, path)
    }

    fn at(&self, key: &str) -> Option<&Val> {
        index().get(key).map(|&i| &self.vals[i])
    }

    /// Changes each time a value changes, and differs between two `Options` built apart: what was
    /// worked out from the settings at a revision still holds while the revision is the same.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn store(&mut self, i: usize, v: Val) -> bool {
        let changed = self.vals[i] != v;
        if changed {
            self.vals[i] = v;
            self.revision = fresh_revision();
        }
        changed
    }

    /// Whether the option is on; `default` when there is no such option.
    pub fn b_or(&self, key: &str, default: bool) -> bool {
        self.at(key).map_or(default, |v| matches!(v, Val::B(true)))
    }

    pub fn b(&self, key: &str) -> bool {
        matches!(self.at(key), Some(Val::B(true)))
    }

    pub fn i(&self, key: &str) -> i32 {
        match self.at(key) {
            Some(Val::I(v)) => *v,
            _ => 0,
        }
    }

    pub fn f(&self, key: &str) -> f64 {
        match self.at(key) {
            Some(Val::F(v)) => *v,
            _ => 0.0,
        }
    }

    pub fn s(&self, key: &str) -> &str {
        match self.at(key) {
            Some(Val::S(v)) => v,
            _ => "",
        }
    }

    /// List of strings (`resourcePacks`…); empty if another type.
    pub fn list(&self, key: &str) -> Vec<String> {
        match self.at(key) {
            Some(Val::L(v)) => v.clone(),
            _ => Vec::new(),
        }
    }

    pub fn ty(&self, key: &str) -> Option<Ty> {
        index().get(key).map(|&i| def(i).0)
    }

    /// Assignment; an out-of-range value falls back to the default (§ 3.1). Returns true if changed.
    pub fn set(&mut self, key: &str, v: Val) -> bool {
        let Some(&i) = index().get(key) else { return false };
        let (ty, default) = def(i);
        let ok = match (ty, &v) {
            (Ty::Int(min, max), Val::I(x)) => (min..=max).contains(x),
            (Ty::Real(min, max), Val::F(x)) => (min..=max).contains(x),
            (Ty::Enum(values), Val::S(s)) => values.contains(&s.as_str()),
            _ => std::mem::discriminant(&v) == std::mem::discriminant(&default),
        };
        let v = if ok {
            v
        } else {
            eprintln!("options: value rejected for {key}: {v:?}");
            default
        };
        self.store(i, snap(key, v))
    }

    pub fn is_default(&self, key: &str) -> bool {
        index().get(key).is_some_and(|&i| self.vals[i] == def(i).1)
    }

    pub fn reset(&mut self, key: &str) {
        if let Some(&i) = index().get(key) {
            self.store(i, def(i).1);
        }
    }

    /// Graphics preset (§ 3.5), except Custom.
    pub fn apply_preset(&mut self) {
        let k = match self.s("graphicsPreset") {
            "fast" => 0,
            "fancy" => 1,
            "fabulous" => 2,
            _ => return,
        };
        let int = |a: [i32; 3]| Val::I(a[k]);
        self.set("biomeBlendRadius", int([1, 2, 2]));
        self.set("renderDistance", int([8, 16, 32]));
        self.set("prioritizeChunkUpdates", int([0, 1, 1]));
        self.set("simulationDistance", int([6, 12, 12]));
        self.set("ao", Val::B(k > 0));
        self.set("renderClouds", Val::S(if k == 0 { "fast" } else { "true" }.into()));
        self.set("particles", int([1, 0, 0]));
        self.set("mipmapLevels", int([2, 4, 4]));
        self.set("entityShadows", Val::B(k > 0));
        self.set("entityDistanceScaling", Val::F([0.75, 1.0, 1.25][k]));
        self.set("menuBackgroundBlurriness", int([2, 5, 5]));
        self.set("cloudRange", int([32, 64, 128]));
        self.set("cutoutLeaves", Val::B(k > 0));
        self.set("improvedFog", Val::B(k > 0));
        self.set("improvedTransparency", Val::B(k == 2));
        self.set("weatherRadius", int([5, 10, 10]));
        self.set("maxAnisotropyBit", int([1, 1, 2]));
        // Fabulous takes RGSS (1) instead of anisotropic (2) on a device with the game's
        // "anisotropy has known issues" hint.
        let fabulous_filtering = if self.anisotropy_has_known_issues { 1 } else { 2 };
        self.set("textureFiltering", int([0, 1, fabulous_filtering]));
    }

    /// Mask of the model parts (bit 0 cape … bit 6 hat).
    pub fn skin_parts(&self) -> u8 {
        MODEL_PARTS
            .iter()
            .enumerate()
            .filter(|(_, p)| self.b(&format!("modelPart_{p}")))
            .fold(0, |m, (i, _)| m | 1 << i)
    }

    /// Client information to send to the server (§ 4.4).
    pub fn client_info(&self) -> ClientInformation {
        ClientInformation {
            language: self.s("lang").to_owned(),
            view_distance: self.i("renderDistance").clamp(2, 32) as u8,
            chat_visibility: self.i("chatVisibility"),
            chat_colors: self.b("chatColors"),
            skin_parts: self.skin_parts(),
            main_hand: i32::from(self.s("mainHand") == "right"),
            text_filtering: false,
            allow_listing: self.b("allowServerListing"),
            particles: self.i("particles"),
        }
    }

    /// Field of view in degrees (stored `(fov − 70) / 40`).
    pub fn fov(&self) -> i32 {
        fov_degrees(self.f("fov"))
    }

    /// Mouse rotation factor (§ 3.9): `(v × 0.6 + 0.2)³ × 8`, the two constants being single
    /// precision ones widened.
    pub fn mouse_factor(&self) -> f64 {
        let f = self.f("mouseSensitivity") * f64::from(0.6f32) + f64::from(0.2f32);
        f * f * f * 8.0
    }
}

/// Name of no key: an action nothing is bound to, and what [`key_name`] gives for a key the game
/// has no name for.
pub const UNBOUND: &str = "key.keyboard.unknown";

/// Keyboard key names (`key.keyboard.*`) of winit's physical codes.
pub fn key_name(k: KeyCode) -> &'static str {
    crate::keynames::key_name(k)
}

/// Key name of a mouse button (0 left, 1 right, 2 middle, 3+ side buttons).
pub fn mouse_name(button: u8) -> String {
    match button {
        0 => "key.mouse.left".into(),
        1 => "key.mouse.right".into(),
        2 => "key.mouse.middle".into(),
        n => format!("key.mouse.{}", u32::from(n) + 1),
    }
}

/// Label of a key (§ 4.3): character of the keyboard layout in uppercase if alone
/// (Z for "Walk Forwards" on AZERTY), otherwise translation.
pub fn key_label(lang: &rc_text::Lang, name: &str) -> String {
    let name = if name.starts_with("key.keyboard.") {
        match crate::keynames::keyboard_label(name) {
            Ok(label) => return label,
            Err(key) => key,
        }
    } else {
        name
    };
    if let Some(t) = lang.map.get(name) {
        return t.clone();
    }
    match name.strip_prefix("key.mouse.") {
        Some(n) => crate::widgets::tr(lang, "key.mouse", &[n.to_owned()]),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The greatest cloud range fits in the radius of the compact formats: raising the
    /// `cloudRange` bound beyond would silently truncate the clouds.
    #[test]
    fn cloud_range_fits_the_packed_radius() {
        let Some((_, Int(_, max), _)) = DEFS.iter().find(|d| d.0 == "cloudRange") else {
            panic!("cloudRange missing or not an integer")
        };
        let radius = crate::sky_mesh::cloud_radius(*max);
        assert!(radius <= crate::sky_mesh::FACE_LIMIT, "radius {radius} for cloudRange {max}");
        assert_eq!(radius, 171);
    }

    /// The revision moves with every change of a value and only then; a copy keeps it (same
    /// values), two settings built apart never share one. What is kept per revision (the video
    /// values of each loop turn, the frame period) relies on it.
    #[test]
    fn revision_changes_with_the_values_only() {
        let mut o = Options::default();
        let start = o.revision();
        assert!(!o.set("maxFps", Val::I(o.i("maxFps"))), "same value: no change");
        assert_eq!(o.revision(), start);
        assert!(o.set("maxFps", Val::I(60)));
        let after_set = o.revision();
        assert_ne!(after_set, start);
        assert_eq!(o.clone().revision(), after_set, "a copy holds the same values");
        o.reset("maxFps");
        let after_reset = o.revision();
        assert_ne!(after_reset, after_set);
        o.reset("maxFps");
        assert_eq!(o.revision(), after_reset, "already the default");
        // A preset writes through the same path.
        o.set("graphicsPreset", Val::S("fast".into()));
        let before_preset = o.revision();
        o.apply_preset();
        assert_ne!(o.revision(), before_preset);
        assert_ne!(Options::default().revision(), Options::default().revision());
        assert_eq!(Options::default(), Options::default(), "equality compares the values only");
    }

    #[test]
    fn unclean_start_resets_fullscreen_and_api() {
        let mut o = Options::parse(
            "version:5141
startedCleanly:false
fullscreen:true
fullscreenResolution:1920x1080@60:24
preferredGraphicsBackend:vulkan
",
        );
        assert!(!o.begin_startup(false));
        assert!(!o.b("fullscreen") && o.s("fullscreenResolution").is_empty() && !o.b("startedCleanly"));
        assert_eq!(o.s("preferredGraphicsBackend"), "default");
        let mut o = Options::parse(
            "startedCleanly:false
",
        );
        o.begin_startup(false);
        assert_eq!(o.s("preferredGraphicsBackend"), "opengl");
        let mut o = Options::parse(
            "version:5141
startedCleanly:false
preferredGraphicsBackend:vulkan
",
        );
        o.begin_startup(true);
        assert_eq!(o.s("preferredGraphicsBackend"), "vulkan");
    }

    #[test]
    fn clean_start_keeps_settings() {
        let mut o = Options::parse(
            "version:5141
fullscreen:true
preferredGraphicsBackend:vulkan
",
        );
        assert!(o.begin_startup(false));
        assert!(o.b("fullscreen") && !o.b("startedCleanly"));
        assert_eq!(o.s("preferredGraphicsBackend"), "vulkan");
    }

    /// Japanese glyph variants on by default only when the system language is Japanese.
    #[test]
    fn japanese_glyph_default_follows_the_system_language() {
        use crate::syslocale::{apple, posix};
        assert_eq!(posix(None, None, Some("ja_JP.UTF-8")).language, "ja");
        assert_eq!(posix(Some(""), Some("ja"), Some("en_US.UTF-8")).language, "ja", "empty LC_ALL skipped");
        assert_eq!(posix(None, None, Some("japanese")).language, "ja");
        assert_ne!(posix(Some("C"), Some("ja_JP.UTF-8"), None).language, "ja", "LC_ALL first");
        assert_ne!(posix(None, None, Some("jam_JM")).language, "ja");
        assert_ne!(posix(None, None, None).language, "ja", "no locale: English");
        assert_eq!(apple(Some("ja"), Some("en_US")).map(|l| l.language).as_deref(), Some("ja"), "macOS");
        let o = Options::default();
        assert_eq!(o.b("japaneseGlyphVariants"), crate::syslocale::japanese());
        assert!(o.is_default("japaneseGlyphVariants"));
        assert!(Options::parse("japaneseGlyphVariants:true\n").b("japaneseGlyphVariants"), "file value kept");
    }

    /// Stored field of view decoded by truncation, like the game: exact on the slider's grid.
    #[test]
    fn fov_decoded_by_truncation() {
        for n in 30..=110 {
            assert_eq!(fov_degrees(f64::from(n - 70) / 40.0), n);
        }
        assert_eq!(Options::parse("fov:0.0125\n").fov(), 70);
        assert_eq!(Options::parse("fov:-0.0125\n").fov(), 69);
        assert_eq!(Options::parse("fov:0.9999\n").fov(), 109);
    }

    #[test]
    fn java_double_format() {
        assert_eq!(java_double(1.0), "1.0");
        assert_eq!(java_double(0.0), "0.0");
        assert_eq!(java_double(0.4375), "0.4375");
        assert_eq!(java_double(0.20860927152317882), "0.20860927152317882");
        assert_eq!(java_double(1e-4), "1.0E-4");
        assert_eq!(java_double(-1.0), "-1.0");
    }

    #[test]
    fn defaults_round_trip_and_order() {
        let o = Options::default();
        let t = o.to_text();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], format!("version:{DATA_VERSION}"));
        assert_eq!(lines[1], "ao:true");
        assert!(lines.contains(&"fov:0.0"));
        assert!(lines.contains(&"graphicsPreset:\"fancy\""));
        assert!(lines.contains(&"lastServer:"));
        assert!(lines.contains(&"lang:en_us"));
        assert!(lines.contains(&"resourcePacks:[]"));
        assert!(lines.contains(&"key_key.forward:key.keyboard.w"));
        assert_eq!(lines.last(), Some(&"modelPart_hat:true"));
        assert_eq!(Options::parse(&t), o);
    }

    #[test]
    fn lenient_reading() {
        let o = Options::parse(
            "renderDistance:33\nsimulationDistance:20\ngamma:true\nrenderClouds:false\nfoo\nmodelPart_cape:TRUE\n\
             graphicsPreset:fast\nmaxFps:261\nsoundCategory_music:0.25\nkey_key.jump:key.keyboard.f",
        );
        assert_eq!(o.i("renderDistance"), 12);
        assert_eq!(o.i("simulationDistance"), 20);
        assert_eq!(o.f("gamma"), 1.0);
        assert_eq!(o.s("renderClouds"), "false");
        assert!(!o.b("modelPart_cape"));
        assert_eq!(o.s("graphicsPreset"), "fast");
        assert_eq!(o.i("maxFps"), 120);
        assert_eq!(o.f("soundCategory_music"), 0.25);
        assert_eq!(o.s("key_key.jump"), "key.keyboard.f");
        assert_eq!(o.skin_parts(), 0x7e);
    }

    #[test]
    fn preset_applies_on_load_unless_custom() {
        let mut o = Options::parse("graphicsPreset:\"fast\"\nrenderDistance:20");
        o.apply_preset();
        assert_eq!(o.i("renderDistance"), 8);
        assert_eq!(o.s("renderClouds"), "fast");
        let mut c = Options::parse("graphicsPreset:\"custom\"\nrenderDistance:20");
        c.apply_preset();
        assert_eq!(c.i("renderDistance"), 20);
        // First launch: Fancy column.
        let mut d = Options::default();
        d.apply_preset();
        assert_eq!((d.i("renderDistance"), d.i("cloudRange"), d.i("textureFiltering")), (16, 64, 1));
    }

    /// Improved fog: off with the Fast preset, on with the two others and by default; a preset other
    /// than Custom also puts improved transparency back at each startup.
    #[test]
    fn presets_set_the_improved_fog_and_transparency() {
        let read = |preset: &str| {
            let mut o = Options::parse(&format!(
                "graphicsPreset:\"{preset}\"\nimprovedFog:false\nimprovedTransparency:true\n"
            ));
            o.apply_preset();
            (o.b("improvedFog"), o.b("improvedTransparency"))
        };
        assert_eq!(read("fast"), (false, false));
        assert_eq!(read("fancy"), (true, false));
        assert_eq!(read("fabulous"), (true, true));
        assert_eq!(read("custom"), (false, true), "kept as written");
        assert!(Options::default().b("improvedFog"));
        assert!(QUALITY.contains(&"improvedFog"), "changing it makes the preset Custom");
    }

    /// Old files: graphics API back to its default before 5117, renamed key before 5121.
    #[test]
    fn files_of_older_versions_are_brought_up_to_date() {
        let text = |version: &str| {
            Options::parse(&format!(
                "{version}preferredGraphicsBackend:\"opengl\"\nkey_key.socialInteractions:key.keyboard.k\n"
            ))
        };
        for (version, api, key) in [
            ("", "default", "key.keyboard.k"),
            ("version:5116\n", "default", "key.keyboard.k"),
            ("version:5117\n", "opengl", "key.keyboard.k"),
            ("version:5120\n", "opengl", "key.keyboard.k"),
            ("version:5121\n", "opengl", "key.keyboard.p"),
        ] {
            let o = text(version);
            assert_eq!((o.s("preferredGraphicsBackend"), o.s("key_key.otherPlayers")), (api, key), "{version}");
        }
    }

    /// Fabulous: anisotropic filtering, or RGSS on a device whose anisotropy has known issues
    /// (the anisotropy level stays 2 either way, like the game).
    #[test]
    fn fabulous_preset_avoids_anisotropy_on_a_device_with_known_issues() {
        let filtering = |issues: bool| {
            let mut o = Options::parse("graphicsPreset:\"fabulous\"");
            o.anisotropy_has_known_issues = issues;
            o.apply_preset();
            (o.i("textureFiltering"), o.i("maxAnisotropyBit"))
        };
        assert_eq!(filtering(false), (2, 2));
        assert_eq!(filtering(true), (1, 2));
        // Fancy and Fast do not depend on it.
        let mut fancy = Options::parse("graphicsPreset:\"fancy\"");
        fancy.anisotropy_has_known_issues = true;
        fancy.apply_preset();
        assert_eq!(fancy.i("textureFiltering"), 1);
    }

    #[test]
    fn client_information() {
        let mut o = Options::default();
        o.set("mainHand", Val::S("left".into()));
        o.set("modelPart_hat", Val::B(false));
        let c = o.client_info();
        assert_eq!((c.language.as_str(), c.view_distance, c.main_hand, c.skin_parts), ("en_us", 12, 0, 0x3f));
        assert!(!o.set("renderDistance", Val::I(99)));
        assert_eq!(o.i("renderDistance"), 12);
    }

    /// File of the official game (`RUSTCRAFT_OPTIONS_SAMPLE`): re-read then rewritten identically.
    #[test]
    fn official_file_round_trip() {
        let Some(p) = rc_data::env_os!("RUSTCRAFT_OPTIONS_SAMPLE") else { return };
        let text = std::fs::read_to_string(p).expect("read");
        let o = Options::parse(&text);
        assert_eq!(o.to_text().replace("\r\n", "\n"), text.replace("\r\n", "\n"));
    }
}
