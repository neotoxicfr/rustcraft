//! What the player is told of the shaders of the packs (`docs/specs/resource-packs.md` § 6.1): a notification, once per
//! pack, and the same sentence over its name in the packs screen. The game has none of this, and the server sees none.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use rc_assets::Assets;
use rc_pack_shaders::{Judge, PackShaders, Replaced};
use rc_text::{Component, Metrics};

use super::PackShaderSources;
use crate::App;
use crate::front::VERSION_NAME;
use crate::gui::Gui;
use crate::pack_stack::PackStack;
use crate::reload::Packs;
use crate::server_packs::hex;

/// What to say of a pack, from the least to the most serious.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Case {
    /// Drawn the way of the pack, slower than ours.
    Slower,
    Terrain,
    /// Rustcraft draws its own way something the game draws with the pack.
    PartlyIgnored,
    /// The compiler of the game is missing: nothing of the pack is drawn with, and the player can do something about it.
    NoCompiler,
}

/// Programs (names in `shaders/core/`) and [`EFFECTS`] that are drawn the way of the packs: none yet.
const DRAWN: &[&str] = &[];
/// Stands for the screen effects in [`DRAWN`].
const EFFECTS: &str = "post_effect";
const EFFECTS_OF_THE_GAME: [&str; 5] =
    ["minecraft:blur", "minecraft:creeper", "minecraft:entity_outline", "minecraft:invert", "minecraft:spider"];

/// What to say of a pack that replaces the program `name`, or [`EFFECTS`].
fn case_of(name: &str, drawn: &[&str]) -> Option<Case> {
    let cost = match name {
        "terrain" => Some(Case::Terrain),
        // Whole screen, light and sky: drawn like ours, nothing to notice.
        EFFECTS | "screenquad" | "blit_depth" | "blit_screen" | "integrate_depth" | "lightmap" | "sky" | "stars"
        | "clouds" | "position_tex" => None,
        "animate_sprite"
        | "animate_sprite_blit"
        | "animate_sprite_interpolate"
        | "block"
        | "debug_point"
        | "entity"
        | "glint"
        | "gui"
        | "item"
        | "oit_composite"
        | "oit_depth_bounds_cull"
        | "panorama"
        | "particle"
        | "position_color"
        | "position_tex_color"
        | "rendertype_beacon_beam"
        | "rendertype_crumbling"
        | "rendertype_end_portal"
        | "rendertype_entity_shadow"
        | "rendertype_leash"
        | "rendertype_lightning"
        | "rendertype_lines"
        | "rendertype_outline"
        | "rendertype_water_mask"
        | "text"
        | "world_border" => Some(Case::Slower),
        // The game draws nothing with it either: made for another version, or for the effects of the pack.
        _ => return None,
    };
    if drawn.contains(&name) { cost } else { Some(Case::PartlyIgnored) }
}

/// What to say of `pack`, one of those of `replaced`; `None`: nothing.
fn case(replaced: &Replaced, pack: &PackShaders, judged: bool, drawn: &[&str]) -> Option<Case> {
    let programs = pack.programs.iter().filter_map(|p| p.id.strip_prefix("minecraft:core/"));
    // One that cannot be read does not exist for the game: it only matters in place of the game's.
    let exists = |id: &String| replaced.sources.chains.contains_key(id) || EFFECTS_OF_THE_GAME.contains(&id.as_str());
    let effects = pack.chains.iter().any(exists).then_some(EFFECTS);
    let drawn = if judged { drawn } else { &[] };
    let worst = programs.chain(effects).filter_map(|name| case_of(name, drawn)).max()?;
    Some(if judged { worst } else { Case::NoCompiler })
}

/// What to say of the pack at `path`, alone over the game. Reads the game's shaders: not for the thread that draws.
pub(crate) fn case_of_pack(path: &Path) -> Option<Case> {
    if !super::enabled() {
        return None;
    }
    let install = rc_data::locate(VERSION_NAME).ok()?;
    let replaced = rc_pack_shaders::scan(&Assets::lazy(&install.client_jar, &[path.to_owned()], None))?;
    case(&replaced, replaced.by_pack.first()?, Judge::open(&install).is_some(), DRAWN)
}

/// Pack to name, and what to say of it, for the packs the file `told` does not list yet: the most serious case, of the
/// highest pack. All are then listed, by what their shaders contain. Without a compiler, said at every load instead.
fn to_tell<'a>(shaders: &'a PackShaderSources, told: &Path, drawn: &[&str]) -> Option<(Case, &'a Path)> {
    let PackShaderSources { replaced, judged } = shaders;
    let old = if *judged { std::fs::read_to_string(told).unwrap_or_default() } else { String::new() };
    let new: Vec<(&PackShaders, String)> = replaced.by_pack.iter().map(|p| (p, hex(&p.digest))).collect();
    let new = || new.iter().filter(|(_, digest)| !old.lines().any(|line| line == digest));
    let found = new()
        .filter_map(|(p, _)| Some((case(replaced, p, *judged, drawn)?, p.path.as_path())))
        .reduce(|top, p| if p.0 > top.0 { p } else { top })?;
    if *judged {
        let lines: String = new().map(|(_, digest)| format!("{digest}\n")).collect();
        let file = std::fs::OpenOptions::new().create(true).append(true).open(told);
        if let Err(e) = file.and_then(|mut f| f.write_all(lines.as_bytes())) {
            eprintln!("{}: {e}", told.display());
        }
    }
    Some(found)
}

/// Whose pack a sentence is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Server,
    World,
    /// A pack of the player, by its title.
    Player(String),
}

impl Owner {
    /// Longest title, in pixels: the names of files are long enough for a notification that finds no room.
    const TITLE_W: i32 = 150;

    pub(crate) fn player(title: &Component, m: &dyn Metrics, lang: &rc_text::Lang) -> Owner {
        let title = rc_text::styled_chars(&rc_text::flatten(title, lang));
        Owner::Player(rc_text::clamp(m, &title, Owner::TITLE_W).iter().map(|c| c.c).collect())
    }

    fn of(path: &Path, stack: &PackStack, gui: &Gui) -> Owner {
        if stack.server.iter().any(|p| p == path) {
            return if stack.world { Owner::World } else { Owner::Server };
        }
        let title = stack.known.iter().find(|p| p.path == path).map(|p| p.title.clone());
        let file = || Component::text(path.file_name().unwrap_or_default().to_string_lossy());
        Owner::player(&title.unwrap_or_else(file), gui, &gui.lang)
    }
}

/// Title and sentence, in French or in English after the language `lang` of the game.
pub(crate) fn text(case: Case, owner: &Owner, lang: &str) -> (&'static str, String) {
    // `fra_de` is a dialect of German.
    let french = lang.starts_with("fr_");
    // The pack at the head of a sentence, then inside one.
    let (pack, of_pack) = match (owner, french) {
        (Owner::Server, true) => ("Le pack du serveur", "du pack du serveur".to_owned()),
        (Owner::Server, false) => ("The server's pack", "the server's pack".to_owned()),
        (Owner::World, true) => ("Le pack de ce monde", "du pack de ce monde".to_owned()),
        (Owner::World, false) => ("This world's pack", "this world's pack".to_owned()),
        (Owner::Player(title), true) => (title.as_str(), format!("de {title}")),
        (Owner::Player(title), false) => (title.as_str(), title.clone()),
    };
    match (case, french) {
        (Case::Slower, true) => (
            "Pack avec shaders",
            format!("{pack} remplace des shaders du jeu : l'affichage peut être plus lent tant qu'il est actif."),
        ),
        (Case::Slower, false) => (
            "Pack with shaders",
            format!("{pack} replaces some of the game's shaders: rendering may be slower while it is on."),
        ),
        (Case::Terrain, true) => (
            "Shaders de terrain",
            format!(
                "{pack} remplace l'affichage du terrain : moins d'images par seconde et plus de mémoire tant qu'il est \
                 actif."
            ),
        ),
        (Case::Terrain, false) => (
            "Terrain shaders",
            format!("{pack} takes over terrain rendering: lower frame rate and more memory while it is on."),
        ),
        (Case::PartlyIgnored, true) => (
            "Shaders en partie ignorés",
            format!("Rustcraft ne sait pas afficher certains shaders {of_pack}. L'affichage normal les remplace."),
        ),
        (Case::PartlyIgnored, false) => (
            "Some shaders ignored",
            format!("Rustcraft cannot display some of the shaders in {of_pack}. Normal rendering is used instead."),
        ),
        (Case::NoCompiler, true) => (
            "Shaders ignorés",
            format!(
                "Compilateur de shaders du jeu introuvable. Lance une fois Minecraft {VERSION_NAME} avec le lanceur \
                 officiel, puis recharge les packs."
            ),
        ),
        (Case::NoCompiler, false) => (
            "Shaders ignored",
            format!(
                "The game's shader compiler was not found. Run Minecraft {VERSION_NAME} once from the official launcher, \
                 then reload the packs."
            ),
        ),
    }
}

impl Packs {
    /// Shaders of the resources in use, once per load: when the loading screen is gone and the server has the reply it
    /// waits for.
    pub(crate) fn shaders_to_tell(&mut self) -> Option<Arc<PackShaderSources>> {
        if !self.shaders_untold || self.reload.is_some() || self.server.awaits_reload() {
            return None;
        }
        self.shaders_untold = false;
        self.shaders.clone()
    }
}

impl App {
    /// On every frame, after the replies to the server: notification on the shaders of the packs just loaded.
    pub(crate) fn shader_warning_tick(&mut self) {
        // Said once: not while the notifications are hidden (HUD, terrain loading screen, end screen).
        if self.hud.hidden || self.win.is_some() || self.front.in_world && self.front.is_open() {
            return;
        }
        let Some(r) = &self.renderer else { return };
        let Some(shaders) = self.packs.shaders_to_tell() else { return };
        let told = rc_data::cache_root().join("shader_warnings.txt");
        let Some((case, path)) = to_tell(&shaders, &told, DRAWN) else { return };
        let owner = Owner::of(path, &self.packs.stack, &r.gui);
        let (title, message) = text(case, &owner, self.options.s("lang"));
        self.toasts.system(&r.gui, &Component::text(title), Some(&Component::text(message)), 10_000.0);
    }
}

#[cfg(test)]
#[path = "warning_tests.rs"]
mod tests;
