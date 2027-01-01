//! Resource pack stack (`docs/specs/resource-packs.md` § 1 to 3): known packs
//! (`vanilla`, built-in packs of the asset index, `resourcepacks` folder), player's choice
//! (`options.txt`) and active server packs; paths in priority order for `resources.rs`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use rc_assets::packs::Compat;
use rc_text::Component;

use crate::options::{Options, Val};

pub(crate) const VANILLA: &str = "vanilla";

/// Optional built-in packs, read from the asset index if it has them.
const BUILT_IN: [&str; 2] = ["programmer_art", HIGH_CONTRAST];

/// Built-in pack switched by the accessibility option "High Contrast".
pub(crate) const HIGH_CONTRAST: &str = "high_contrast";

/// A known pack.
#[derive(Debug, Clone)]
pub(crate) struct PackEntry {
    pub id: String,
    pub title: Component,
    pub description: Component,
    pub compat: Compat,
    /// File or folder of the pack; `vanilla`: version jar (icon only).
    pub path: PathBuf,
    /// Required (never removed from the selected ones): the resources' `vanilla`.
    pub required: bool,
    /// Key of the source written after the description (`None`: a pack of the folder of resource
    /// packs, whose description stays alone).
    pub source: Option<&'static str>,
    /// Joins a list at its end (the `vanilla` packs) instead of its head.
    pub bottom: bool,
}

/// Known packs, player's choice, server packs.
#[derive(Default)]
pub(crate) struct PackStack {
    /// Known packs, sorted by id.
    pub known: Vec<PackEntry>,
    /// Player's choice, from bottom to top (order of `resourcePacks`).
    pub selected: Vec<String>,
    /// Active server packs, in order of arrival (the last has priority).
    pub server: Vec<PathBuf>,
    /// `server` carries the singleplayer world pack (`resources.zip`): "World" source on screen.
    pub world: bool,
}

/// `resourcepacks` folder of the game folder.
pub(crate) fn pack_dir() -> PathBuf {
    crate::servers::game_dir().join("resourcepacks")
}

fn description(v: &serde_json::Value) -> Component {
    rc_client::status::json_component(v).unwrap_or_else(|| Component::text(""))
}

/// Name and path of the built-in packs that the asset index lists.
pub(crate) type BuiltInPaths = Vec<(String, PathBuf)>;

/// Paths of the built-in packs in the launcher's objects (`minecraft/resourcepacks/<name>.zip`), kept in
/// `kept` once the index could be read: like the game, which reads it at launch only, that half
/// megabyte of JSON is decoded once.
pub(crate) fn built_in_paths(install: &rc_data::Install, kept: Option<&OnceLock<BuiltInPaths>>) -> BuiltInPaths {
    if let Some(paths) = kept.and_then(OnceLock::get) {
        return paths.clone();
    }
    let Some((index, objects)) = install.asset_index() else { return Vec::new() };
    let Some(v) = std::fs::read(&index).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
        return Vec::new();
    };
    let paths: BuiltInPaths = BUILT_IN
        .iter()
        .filter_map(|n| {
            let h = v["objects"][format!("minecraft/resourcepacks/{n}.zip")]["hash"].as_str()?;
            Some(((*n).to_owned(), objects.join(h.get(..2)?).join(h)))
        })
        .collect();
    if let Some(kept) = kept {
        let _ = kept.set(paths.clone());
    }
    paths
}

/// Entries of a folder with their size and date, and those directly inside its own folders.
type FolderState = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn folder_state(dir: &Path) -> FolderState {
    fn list(dir: &Path, folders: bool, out: &mut FolderState) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            // A folder counts by what it holds: its own date may follow late on Windows.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if folders {
                    list(&path, false, out);
                }
                out.push((path, 0, None));
            } else {
                let m = e.metadata().ok();
                out.push((path, m.as_ref().map_or(0, |m| m.len()), m.and_then(|m| m.modified().ok())));
            }
        }
    }
    let mut out = Vec::new();
    list(dir, true, &mut out);
    out.sort();
    out
}

/// Watch of the pack folder shown by a pack screen: its packs, each an archive to open, are read
/// again only once it has changed (a pack added, removed, or a file at the root of a pack
/// folder edited), one second after the last change like the game, which so leaves alone a pack
/// still being copied.
pub(crate) struct FolderWatch {
    dir: PathBuf,
    looked: Instant,
    state: FolderState,
    reread_at: Option<Instant>,
    /// Read again every second, changed or not (old path of the data pack screen).
    pub blind: bool,
}

impl FolderWatch {
    /// Time between two looks at the names and dates.
    const LOOK: Duration = Duration::from_millis(250);
    const SECOND: Duration = Duration::from_secs(1);

    /// To make before reading the packs: a change that comes in between is then seen.
    pub fn new(dir: PathBuf, now: Instant) -> FolderWatch {
        FolderWatch { state: folder_state(&dir), dir, looked: now, reread_at: None, blind: false }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Called every frame; true when the packs are to be read again.
    pub fn due(&mut self, now: Instant) -> bool {
        let wait = if self.blind { Self::SECOND } else { Self::LOOK };
        if now.saturating_duration_since(self.looked) >= wait {
            self.looked = now;
            if self.blind {
                self.reread_at = Some(now);
            } else {
                let state = folder_state(&self.dir);
                if state != self.state {
                    self.state = state;
                    self.reread_at = Some(now + Self::SECOND);
                }
            }
        }
        self.reread_at.take_if(|at| *at <= now).is_some()
    }

    /// The screen itself put packs into the folder: read again at once.
    pub fn changed_here(&mut self, now: Instant) {
        self.state = folder_state(&self.dir);
        self.reread_at = Some(now);
    }
}

/// All the known packs (§ 1, 2), sorted by id.
pub(crate) fn scan() -> Vec<PackEntry> {
    static BUILT_IN_PATHS: OnceLock<BuiltInPaths> = OnceLock::new();
    let mut out = Vec::new();
    let mut built_in = Vec::new();
    if let Ok(install) = rc_data::locate(rc_data::game::VERSION) {
        let kept = rc_data::opt_switch!("RUSTCRAFT_OPT_PACK_INDEX_KEPT").then_some(&BUILT_IN_PATHS);
        built_in = built_in_paths(&install, kept);
        out.push(PackEntry {
            id: VANILLA.into(),
            title: Component::translate("resourcePack.vanilla.name", vec![]),
            description: Component::translate("resourcePack.vanilla.description", vec![]),
            compat: Compat::Compatible,
            path: install.client_jar,
            required: true,
            source: Some("pack.source.builtin"),
            bottom: true,
        });
    }
    for (name, path) in built_in {
        let Some(meta) =
            rc_assets::packs::read_root(&path, "pack.mcmeta").and_then(|b| rc_assets::packs::parse_meta(&b))
        else {
            continue;
        };
        out.push(PackEntry {
            title: Component::translate(format!("resourcePack.{name}.name"), vec![]),
            id: name,
            description: description(&meta.description),
            compat: meta.compat,
            path,
            required: false,
            source: Some("pack.source.builtin"),
            bottom: false,
        });
    }
    let dir = pack_dir();
    let _ = std::fs::create_dir_all(&dir);
    for p in rc_assets::packs::discover(&dir, crate::servers::allowed_symlinks()) {
        out.push(PackEntry {
            id: p.id,
            title: Component::text(p.name),
            description: description(&p.meta.description),
            compat: p.meta.compat,
            path: p.path,
            required: false,
            source: None,
            bottom: false,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

impl PackStack {
    pub fn get(&self, id: &str) -> Option<&PackEntry> {
        self.known.iter().find(|p| p.id == id)
    }

    /// Startup (§ 3): known packs, choices of `options.txt` validated (absent and now
    /// incompatible ones removed, `vanilla` put back at the bottom if missing), settings rewritten if changed.
    pub fn startup(opts: &mut Options, options_path: &Path) -> PackStack {
        let mut s = PackStack { known: scan(), ..Default::default() };
        let mut incompatible = opts.list("incompatibleResourcePacks");
        let mut selected: Vec<String> = Vec::new();
        for id in opts.list("resourcePacks") {
            let found =
                s.get(&id).or_else(|| (!id.starts_with("file/")).then(|| s.get(&format!("file/{id}"))).flatten());
            let Some(p) = found else {
                eprintln!("resource pack removed from the settings (absent): {id}");
                continue;
            };
            if !p.compat.ok() && !incompatible.contains(&id) {
                eprintln!("resource pack removed from the settings (now incompatible): {id}");
                continue;
            }
            if p.compat.ok() {
                incompatible.retain(|x| *x != id);
            }
            if !selected.contains(&p.id) {
                selected.push(p.id.clone());
            }
        }
        if s.get(VANILLA).is_some() && !selected.iter().any(|x| x == VANILLA) {
            selected.insert(0, VANILLA.into());
        }
        s.selected = selected;
        if s.settle_options(opts) {
            let _ = opts.save(options_path);
        }
        s
    }

    /// Writes the validated choices; true if any setting changed, `incompatibleResourcePacks` included
    /// (a pack that became compatible again leaves that list even when `resourcePacks` stays the same).
    fn settle_options(&self, opts: &mut Options) -> bool {
        let before = opts.revision();
        self.write_options(opts);
        opts.revision() != before
    }

    fn incompatible_selected(&self) -> Vec<String> {
        self.selected.iter().filter(|id| self.get(id).is_some_and(|p| !p.compat.ok())).cloned().collect()
    }

    /// Writes `resourcePacks` and `incompatibleResourcePacks`; true if `resourcePacks` changed.
    pub fn write_options(&self, opts: &mut Options) -> bool {
        let changed = opts.set("resourcePacks", Val::L(self.selected.clone()));
        opts.set("incompatibleResourcePacks", Val::L(self.incompatible_selected()));
        changed
    }

    /// Paths of the packs above the jar, decreasing priority: server packs (last
    /// arrived first), then the player's choice from top to bottom. Packs chosen below `vanilla`
    /// are not stacked (the jar remains the last source).
    pub fn paths(&self) -> Vec<PathBuf> {
        let (mut out, player) = self.split_paths();
        out.extend(player);
        out
    }

    /// [`PackStack::paths`] in two: server packs, then the player's choice.
    pub fn split_paths(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let server: Vec<PathBuf> = self.server.iter().rev().cloned().collect();
        let mut player = Vec::new();
        for id in self.selected.iter().rev() {
            if id == VANILLA {
                break;
            }
            if let Some(p) = self.get(id) {
                player.push(p.path.clone());
            }
        }
        (server, player)
    }

    /// Loading failed (default font): player's choices removed like the game (only
    /// `vanilla`, imposed, stays), server packs too if `all`; both settings lists
    /// are emptied, like the game.
    pub fn drop_after_failure(&mut self, all: bool, opts: &mut Options) {
        self.selected.retain(|id| id == VANILLA);
        if all {
            self.server.clear();
            self.world = false;
        }
        opts.set("resourcePacks", Val::L(Vec::new()));
        opts.set("incompatibleResourcePacks", Val::L(Vec::new()));
    }

    /// The player chose packs that a failure can take away: without any, only the session can be given up.
    pub fn can_drop_any(&self) -> bool {
        self.selected.iter().any(|id| id != VANILLA)
    }

    /// "High Contrast" option switched: its pack goes on top of the chosen ones, or leaves them,
    /// like the game. True if the choice changed (an absent pack is never added).
    pub fn set_high_contrast(&mut self, on: bool) -> bool {
        let chosen = self.selected.iter().any(|id| id == HIGH_CONTRAST);
        if on && !chosen && self.get(HIGH_CONTRAST).is_some() {
            self.selected.push(HIGH_CONTRAST.into());
            true
        } else if !on && chosen {
            self.selected.retain(|id| id != HIGH_CONTRAST);
            true
        } else {
            false
        }
    }

    /// Rereads the folder (screen open, folder modified, resources reloaded): choices kept if they
    /// still exist.
    pub fn rescan(&mut self) {
        self.set_known(scan());
    }

    fn set_known(&mut self, known: Vec<PackEntry>) {
        self.selected.retain(|id| known.iter().any(|p| p.id == *id));
        self.known = known;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> PackEntry {
        PackEntry {
            id: id.into(),
            title: Component::text(id),
            description: Component::text(""),
            compat: Compat::Compatible,
            path: PathBuf::from(id),
            required: id == VANILLA,
            source: None,
            bottom: id == VANILLA,
        }
    }

    #[test]
    fn priority_order() {
        let s = PackStack {
            known: vec![entry("file/a"), entry("file/b"), entry("file/c"), entry(VANILLA)],
            selected: vec!["file/c".into(), VANILLA.into(), "file/a".into(), "file/b".into()],
            server: vec![PathBuf::from("s1"), PathBuf::from("s2")],
            world: false,
        };
        let p: Vec<String> = s.paths().iter().map(|p| p.display().to_string()).collect();
        assert_eq!(p, ["s2", "s1", "file/b", "file/a"]);
    }

    /// Folder read again when the resources reload (F3+T): a pack gone from it leaves the chosen ones and
    /// the paths to load, a new one is only known.
    #[test]
    fn a_pack_gone_from_the_folder_is_no_longer_loaded() {
        let mut s = PackStack {
            known: vec![entry("file/a"), entry("file/b"), entry(VANILLA)],
            selected: vec![VANILLA.into(), "file/a".into(), "file/b".into()],
            ..Default::default()
        };
        s.set_known(vec![entry("file/b"), entry("file/c"), entry(VANILLA)]);
        assert_eq!(s.selected, [VANILLA, "file/b"]);
        assert_eq!(s.paths(), [PathBuf::from("file/b")]);
        assert!(s.get("file/c").is_some());
    }

    #[test]
    fn failed_load_drops_the_choices_like_the_game() {
        let mut s = PackStack {
            known: vec![entry("file/a"), entry(VANILLA)],
            selected: vec![VANILLA.into(), "file/a".into()],
            server: vec![PathBuf::from("s1")],
            world: false,
        };
        let mut o = Options::default();
        s.drop_after_failure(false, &mut o);
        assert_eq!(s.selected, [VANILLA]);
        assert!(o.list("resourcePacks").is_empty());
        assert_eq!(s.server.len(), 1);
        s.drop_after_failure(true, &mut o);
        assert!(s.paths().is_empty());
    }

    /// Startup: a pack listed as incompatible became compatible again, `resourcePacks` unchanged. Its
    /// removal from `incompatibleResourcePacks` must count as a change so the settings get saved; the
    /// old pair of writes missed it (the first one already cleared the list, the second saw nothing).
    #[test]
    fn startup_saves_a_pack_leaving_the_incompatible_list() {
        let s = PackStack {
            known: vec![entry(VANILLA), entry("file/a")],
            selected: vec![VANILLA.into(), "file/a".into()],
            ..Default::default()
        };
        let mut o = Options::default();
        o.set("resourcePacks", Val::L(s.selected.clone()));
        o.set("incompatibleResourcePacks", Val::L(vec!["file/a".into()]));
        let mut old = o.clone();
        let old_changed = s.write_options(&mut old)
            || old.set("incompatibleResourcePacks", Val::L(s.incompatible_selected()));
        assert!(!old_changed, "the old check saw no change");
        assert!(s.settle_options(&mut o));
        assert!(o.list("incompatibleResourcePacks").is_empty());
        assert!(!s.settle_options(&mut o), "nothing left to save");
    }

    /// "High Contrast" on: the built-in pack goes on top of the chosen ones (first in priority);
    /// off: it leaves them; nothing changes when it is already in that state or absent.
    #[test]
    fn high_contrast_switch_adds_the_pack_on_top_or_removes_it() {
        let mut s = PackStack {
            known: vec![entry("file/a"), entry(HIGH_CONTRAST), entry(VANILLA)],
            selected: vec![VANILLA.into(), "file/a".into()],
            ..Default::default()
        };
        assert!(s.set_high_contrast(true));
        assert_eq!(s.selected, [VANILLA, "file/a", HIGH_CONTRAST]);
        assert_eq!(s.paths()[0], PathBuf::from(HIGH_CONTRAST));
        assert!(!s.set_high_contrast(true), "already chosen");
        assert!(s.set_high_contrast(false));
        assert_eq!(s.selected, [VANILLA, "file/a"]);
        assert!(!s.set_high_contrast(false));
        s.known.retain(|p| p.id != HIGH_CONTRAST);
        assert!(!s.set_high_contrast(true), "absent pack never added");
    }
}
