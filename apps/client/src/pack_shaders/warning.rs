//! What the player is told of the shaders of the packs (`docs/specs/resource-packs.md` § 6.1): a notification, once per
//! pack, and the same sentence over its name in the packs screen. The game has none of this, and the server sees none.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use rc_assets::Assets;
use rc_pack_shaders::PackShaders;
use rc_text::{Component, Metrics};

use super::{PackShaderSources, Unjudged};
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

/// Programs (names in `shaders/core/`) and [`EFFECTS`] that are drawn the way of the packs, wherever the game draws with
/// them: `screenquad` is not, the composition of improved transparency being ours, nor are [`PARTLY_DRAWN`].
const DRAWN: &[&str] = &[
    EFFECTS,
    "blit_depth",
    "blit_screen",
    "block",
    "clouds",
    "debug_point",
    "entity",
    "glint",
    "gui",
    "integrate_depth",
    "item",
    "lightmap",
    "panorama",
    "particle",
    "position_tex",
    "rendertype_beacon_beam",
    "rendertype_crumbling",
    "rendertype_end_portal",
    "rendertype_entity_shadow",
    "rendertype_leash",
    "rendertype_lightning",
    "rendertype_lines",
    "rendertype_outline",
    "rendertype_water_mask",
    "sky",
    "stars",
    "text",
    "world_border",
];
/// Programs drawn the way of the packs in the world, but not always in the interface: the chart of the profiler (F3+1) is
/// ours unless the pack also replaces a program of the interface.
#[cfg(test)]
pub(super) const PARTLY_DRAWN: &[&str] = &["position_color"];
/// Stands for the screen effects in [`DRAWN`].
const EFFECTS: &str = "post_effect";
const EFFECTS_OF_THE_GAME: [&str; 5] =
    ["minecraft:blur", "minecraft:creeper", "minecraft:entity_outline", "minecraft:invert", "minecraft:spider"];

/// `name`, of `shaders/core/`, is drawn the way of the packs.
#[cfg(test)]
pub(super) fn is_drawn(name: &str) -> bool {
    DRAWN.contains(&name)
}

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

/// What to say of `pack`, one of those of `shaders`; `None`: nothing.
fn case(shaders: &PackShaderSources, pack: &PackShaders, drawn: &[&str]) -> Option<Case> {
    let PackShaderSources { replaced, unjudged, left_out } = shaders;
    let programs = pack.programs.iter().filter_map(|p| Some((p.id.strip_prefix("minecraft:core/")?, &p.id)));
    // One that cannot be read does not exist for the game: it only matters in place of the game's.
    let exists = |id: &String| replaced.sources.chains.contains_key(id) || EFFECTS_OF_THE_GAME.contains(&id.as_str());
    let drawn = if unjudged.is_none() { drawn } else { &[] };
    let effects = pack.chains.iter().filter(|id| exists(id)).map(|id| (EFFECTS, id));
    let of = |(name, id): (&str, &String)| case_of(name, if left_out.contains(id) { &[] } else { drawn });
    let worst = programs.chain(effects).filter_map(of).max()?;
    Some(if *unjudged == Some(Unjudged::NoCompiler) { Case::NoCompiler } else { worst })
}

/// What to say of the pack at `path`, alone over the game; nothing if the game refuses it: it would not be drawn our way,
/// it would not load. Compiles what it replaces: not for the thread that draws.
pub(crate) fn case_of_pack(path: &Path) -> Option<Case> {
    if !super::enabled() {
        return None;
    }
    let install = rc_data::locate(VERSION_NAME).ok()?;
    let assets = Assets::lazy(&install.client_jar, &[path.to_owned()], None);
    let shaders = super::accepted(&assets, |replaced| super::verdict_of_the_game(&install, replaced)).ok()??;
    case(&shaders, shaders.replaced.by_pack.first()?, DRAWN)
}

/// Pack to name, and what to say of it, for the packs the file `told` does not list yet: the most serious case, of the
/// highest pack. All are then listed, by what their shaders contain and by case: a pack left out in part, whose terrain
/// a later version draws, is spoken of again. Without a compiler, said at every load instead.
fn to_tell<'a>(shaders: &'a PackShaderSources, told: &Path, drawn: &[&str]) -> Option<(Case, &'a Path)> {
    let once = shaders.unjudged != Some(Unjudged::NoCompiler);
    let old = if once { std::fs::read_to_string(told).unwrap_or_default() } else { String::new() };
    let line = |p: &'a PackShaders| {
        let case = case(shaders, p, drawn)?;
        Some((case, p.path.as_path(), format!("{} {case:?}", hex(&p.digest))))
    };
    let mut new: Vec<(Case, &Path, String)> = shaders.replaced.by_pack.iter().filter_map(line).collect();
    new.retain(|(.., line)| !old.lines().any(|l| l == line));
    let found = new.iter().map(|&(case, path, _)| (case, path)).reduce(|top, p| if p.0 > top.0 { p } else { top })?;
    if once {
        let lines: String = new.iter().map(|(.., line)| format!("{line}\n")).collect();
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
    /// Shaders of the resources in use, once per load and when improved transparency leaves more of them out: when the server has the reply it waits for and a notification
    /// would be seen. `in_world`: past the connection screen; `covered`: something else than the packs hides the
    /// notifications. The loading screen, the packs screen and the prompt of the server are drawn over them; the packs of
    /// a server or of a world loaded on the way into it wait for its terrain, whose screen covers them too.
    pub(crate) fn shaders_to_tell(&mut self, in_world: bool, covered: bool) -> Option<Arc<PackShaderSources>> {
        let shut = self.reload.is_some() || self.screen.is_some() || self.server.prompt_open();
        let on_the_way = !in_world && !self.stack.server.is_empty();
        if !self.shaders_untold || covered || shut || on_the_way || self.server.awaits_reload() {
            return None;
        }
        self.shaders_untold = false;
        let mut shaders = self.shaders.clone()?;
        if !self.left_out_by_transparency.is_empty() {
            Arc::make_mut(&mut shaders).left_out.extend(self.left_out_by_transparency.iter().cloned());
        }
        Some(shaders)
    }
}

impl App {
    /// On every frame, after the replies to the server: notification on the shaders of the packs just loaded.
    pub(crate) fn shader_warning_tick(&mut self) {
        // Said once: not while the notifications are hidden, or under what is drawn after them.
        let covered = self.hud.hidden
            || self.win.is_some()
            || self.exact.dialog.is_some()
            || self.chat.confirm.is_some()
            || self.debug.options_open()
            || self.front.covers_notifications();
        let Some(r) = &self.renderer else { return };
        self.packs.leave_out_by_transparency(r.left_out_by_transparency());
        let Some(shaders) = self.packs.shaders_to_tell(self.front.in_world, covered) else { return };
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
