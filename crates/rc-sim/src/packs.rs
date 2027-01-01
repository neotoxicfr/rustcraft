//! Repository of a world's data packs, like game 26.3: base pack (`vanilla`),
//! experimental feature packs stored in the jar (`data/minecraft/datapacks/<id>`) and
//! packs from the world's `datapacks` folder (folder with a `pack.mcmeta`, or `.zip` archive).
//! The selection starts from `DataPacks` and `enabled_features` of level.dat; the chosen packs are
//! then stacked in order on the jar's data: a file replaces the one below it,
//! a tag is added to it (except `replace`). Everything that reads the jar afterwards (registries and
//! tags, recipes and loot, functions, advancements) therefore sees the stack.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_data::pack_format::{self, Compat};
use rc_data::symlinks::SymlinkRules;
use rc_proto::nbt::Nbt;
use serde_json::Value;

use crate::registries::{Jar, StackedFrom};

pub const VANILLA: &str = "vanilla";
pub const VANILLA_FLAG: &str = "minecraft:vanilla";
/// Feature flag of the redstone experiments (oriented updates, the wire's second evaluator).
pub const REDSTONE_EXPERIMENTS_FLAG: &str = "minecraft:redstone_experiments";
/// Feature flag of the improved minecarts (`crate::minecart::improved`).
pub const MINECART_IMPROVEMENTS_FLAG: &str = "minecraft:minecart_improvements";
/// Known feature flags, in their registry order.
pub const FLAGS: [&str; 4] =
    ["minecraft:vanilla", "minecraft:trade_rebalance", REDSTONE_EXPERIMENTS_FLAG, MINECART_IMPROVEMENTS_FLAG];
/// Folder of the feature packs in the jar.
pub(crate) const BUILTIN_DIR: &str = "data/minecraft/datapacks/";
/// Current format (major, minor) of the data packs.
const FORMAT: pack_format::Format = rc_data::game::DATA_PACK;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    BuiltIn,
    Feature,
    World,
}

impl Source {
    /// Translation key of the source (`/datapack list`).
    pub fn key(self) -> &'static str {
        match self {
            Source::BuiltIn => "pack.source.builtin",
            Source::Feature => "pack.source.feature",
            Source::World => "pack.source.world",
        }
    }

    /// Is a new pack from this source added automatically? (Not the feature packs.)
    fn automatic(self) -> bool {
        self != Source::Feature
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Loc {
    Vanilla,
    /// Prefix in the jar (`data/minecraft/datapacks/<id>/`).
    Jar(String),
    Dir(PathBuf),
    Zip(PathBuf),
}

/// Available pack.
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub id: String,
    pub source: Source,
    /// Description text (JSON of the `pack.mcmeta`).
    pub description: Value,
    /// Requested flags, in registry order.
    pub features: Vec<String>,
    /// Its declared formats compared with the current one (shown by the creation screen; a world
    /// loads the pack all the same).
    pub compat: Compat,
    /// Overlay folders applicable to the current format, in declared order.
    overlays: Vec<String>,
    loc: Loc,
    /// `filter` section of the `pack.mcmeta` (`{"filter": …}`), compiled at stacking: it hides
    /// the files of the packs placed below.
    filter: Option<Value>,
}

impl Pack {
    /// Title (`/datapack list`): that of the base pack, otherwise its name.
    pub fn title(&self) -> rc_text::Component {
        match self.source {
            Source::BuiltIn => rc_text::Component::translate("dataPack.vanilla.name", Vec::new()),
            Source::Feature => rc_text::Component::text(self.id.clone()),
            Source::World => rc_text::Component::text(self.id.strip_prefix("file/").unwrap_or(&self.id).to_owned()),
        }
    }

    /// Description as text (fallback: empty).
    pub fn description_text(&self) -> rc_text::Component {
        rc_text::from_nbt(&crate::recipes::json_to_nbt(&self.description)).unwrap_or_else(|| rc_text::Component::text(""))
    }

    /// Folder or archive of a pack of a data pack folder.
    pub fn path(&self) -> Option<&Path> {
        match &self.loc {
            Loc::Dir(p) | Loc::Zip(p) => Some(p),
            Loc::Vanilla | Loc::Jar(_) => None,
        }
    }
}

/// The game's own packs without their files: the base pack and the feature packs, for the screens
/// that only offer them.
pub fn builtin_cards() -> Vec<Pack> {
    let feature = |flag: &&str| {
        let id = flag.strip_prefix("minecraft:").unwrap_or(flag);
        Pack {
            id: id.to_owned(),
            source: Source::Feature,
            description: serde_json::json!({ "translate": format!("dataPack.{id}.description") }),
            features: vec![(*flag).to_owned()],
            compat: Compat::Compatible,
            overlays: Vec::new(),
            loc: Loc::Jar(format!("{BUILTIN_DIR}{id}/")),
            filter: None,
        }
    };
    std::iter::once(base_pack()).chain(FLAGS.iter().filter(|f| **f != VANILLA_FLAG).map(feature)).collect()
}

fn base_pack() -> Pack {
    Pack {
        id: VANILLA.into(),
        source: Source::BuiltIn,
        description: serde_json::json!({ "translate": "dataPack.vanilla.description" }),
        features: vec![VANILLA_FLAG.into()],
        compat: Compat::Compatible,
        overlays: Vec::new(),
        filter: None,
        loc: Loc::Vanilla,
    }
}

/// Built-in packs: the base pack and the jar's feature packs.
pub(crate) fn builtin(jar: &Jar) -> Vec<Pack> {
    let mut out = vec![base_pack()];
    for (name, bytes) in &jar.files {
        let Some(id) = name.strip_prefix(BUILTIN_DIR).and_then(|r| r.strip_suffix("/pack.mcmeta")) else { continue };
        if id.contains('/') {
            continue;
        }
        if let Some(m) = parse_meta(bytes) {
            out.push(m.into_pack(id.to_owned(), Source::Feature, Loc::Jar(format!("{BUILTIN_DIR}{id}/"))));
        }
    }
    out
}

/// `builtin` packs and packs from the world's `datapacks` folder (reread on every call,
/// like the game before every list or reload), sorted by id.
pub(crate) fn with_world(builtin: &[Pack], world: &Path, links: &SymlinkRules) -> Vec<Pack> {
    let mut out = builtin.to_vec();
    out.extend(folder_packs(&world.join("datapacks"), links));
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Packs of a data pack folder (a world's `datapacks`, or the folder of the world creation
/// screen), with their `file/<name>` ids, in folder order. A linked entry is followed if `links`
/// allows its target, under the name of the link; a pack holding one refused link is ignored
/// whole, like in the game.
pub fn folder_packs(dir: &Path, links: &SymlinkRules) -> Vec<Pack> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let mut refused = Vec::new();
        let path = match links.pack_entry(&e.path(), &mut refused) {
            Ok(path) => path,
            Err(err) => {
                eprintln!("singleplayer: data pack {name} ignored ({err})");
                continue;
            }
        };
        if let Some(f) = refused.first() {
            let (link, target) = (f.link.display(), f.target.display());
            eprintln!("singleplayer: data pack {name} ignored (symbolic link refused {link} -> {target})");
            continue;
        }
        let Some(path) = path else { continue };
        let (bytes, loc) = if path.is_dir() {
            (std::fs::read(path.join("pack.mcmeta")).ok(), Loc::Dir(path))
        } else {
            (zip_entry(&path, "pack.mcmeta"), Loc::Zip(path))
        };
        match bytes.as_deref().and_then(parse_meta) {
            Some(m) => out.push(m.into_pack(format!("file/{name}"), Source::World, loc)),
            None => eprintln!("singleplayer: data pack {name} ignored (pack.mcmeta missing or invalid)"),
        }
    }
    out
}

/// The data packs a running server knows. The world's folder is read at opening, by `/reload` and
/// by `/datapack list` only: a pack added since is unknown to every other command.
#[derive(Default)]
pub struct Known {
    pub(crate) builtin: Vec<Pack>,
    /// Available packs, sorted by id.
    pub(crate) available: Vec<Pack>,
    /// Ids of the chosen packs among them, in order.
    pub(crate) selected: Vec<String>,
}

impl Known {
    pub(crate) fn new(builtin: Vec<Pack>, available: Vec<Pack>, selected: Vec<String>) -> Known {
        Known { builtin, available, selected }
    }

    /// Reads the world's folder again; a chosen pack that left it is forgotten.
    pub(crate) fn refresh(&mut self, world: &Path, links: &SymlinkRules) {
        self.available = with_world(&self.builtin, world, links);
        self.selected.retain(|id| self.available.iter().any(|p| p.id == *id));
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Pack> {
        self.available.iter().find(|p| p.id == id)
    }
}

struct Meta {
    description: Value,
    compat: Compat,
    features: Vec<String>,
    overlays: Vec<String>,
    filter: Option<Value>,
}

impl Meta {
    fn into_pack(self, id: String, source: Source, loc: Loc) -> Pack {
        Pack {
            id,
            source,
            description: self.description,
            features: self.features,
            compat: self.compat,
            overlays: self.overlays,
            loc,
            filter: self.filter,
        }
    }
}

/// `pack.mcmeta`: mandatory description (otherwise the pack is ignored, like the game, whose fallback
/// read only keeps it); unknown flags or invalid overlays section:
/// pack ignored.
fn parse_meta(bytes: &[u8]) -> Option<Meta> {
    let v = pack_format::meta_json(bytes)?;
    let pack = v.get("pack")?.as_object()?;
    let description = pack.get("description").filter(|d| !d.is_null())?;
    let compat = pack_format::compat(pack_format::pack_range(pack, pack_format::LAST_DATA), FORMAT);
    let mut features = Vec::new();
    if let Some(f) = v.get("features") {
        for x in f.get("enabled")?.as_array()? {
            let id = id_of(x.as_str()?);
            if !FLAGS.contains(&id.as_str()) {
                return None;
            }
            features.push(id);
        }
    }
    let features = FLAGS.iter().filter(|f| features.iter().any(|x| x == *f)).map(|f| (*f).to_owned()).collect();
    let overlays = pack_format::overlays(&v, pack_format::LAST_DATA, FORMAT)?;
    // Unreadable `filter` section: the game keeps the pack, without a filter (`stack`).
    let filter = v.get("filter").map(|f| serde_json::json!({ "filter": f }));
    Some(Meta { description: description.clone(), compat, features, overlays, filter })
}

/// Id completed with the `minecraft` namespace, left out or empty.
pub(crate) fn id_of(s: &str) -> String {
    let s = s.strip_prefix(':').unwrap_or(s);
    if s.contains(':') { s.to_owned() } else { format!("minecraft:{s}") }
}

/// Computed selection: chosen packs in order (the last wins), available ones not
/// chosen, world flags (registry order).
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
    pub features: Vec<String>,
}

impl Selection {
    /// Nothing but the base pack: the stack is the jar itself.
    pub fn vanilla_only(&self) -> bool {
        self.enabled.len() == 1 && self.enabled[0] == VANILLA
    }
}

/// Packs of a world being created, from the lists of its screen: those a load of the game keeps, every
/// feature being allowed and none imposed.
pub fn new_world_choice(avail: &[Pack], enabled: &[String], disabled: &[String]) -> Vec<String> {
    kept(avail, enabled, disabled, &FLAGS.map(str::to_owned))
}

/// The `enabled` packs present in order, then each available one absent from `disabled` added
/// automatically (automatic source and all flags allowed) or removed (missing flags);
/// none: `vanilla`.
fn kept(avail: &[Pack], enabled: &[String], disabled: &[String], allowed: &[String]) -> Vec<String> {
    let subset = |f: &[String]| f.iter().all(|x| allowed.contains(x));
    let mut sel: Vec<String> = Vec::new();
    for id in enabled {
        if avail.iter().any(|p| p.id == *id) {
            if !sel.contains(id) {
                sel.push(id.clone());
            }
        } else {
            eprintln!("singleplayer: data pack {id} missing");
        }
    }
    for p in avail {
        if disabled.contains(&p.id) {
            continue;
        }
        let chosen = sel.contains(&p.id);
        if !chosen && p.source.automatic() {
            if subset(&p.features) {
                sel.push(p.id.clone());
            } else {
                eprintln!("singleplayer: pack {} not loaded, features missing", p.id);
            }
        }
        if chosen && !subset(&p.features) {
            eprintln!("singleplayer: pack {} disabled, features not enabled for this world", p.id);
            sel.retain(|x| *x != p.id);
        }
    }
    if sel.is_empty() {
        sel.push(VANILLA.into());
    }
    sel
}

/// Choice of the packs of an existing world, like the game on opening and reloading: those
/// [`kept`]. The world's flags (`world_flags`) are both allowed and imposed:
/// an imposed flag that no chosen pack provides makes the feature pack that carries it be added.
pub fn select(avail: &[Pack], enabled: &[String], disabled: &[String], world_flags: &[String]) -> Selection {
    let subset = |f: &[String]| f.iter().all(|x| world_flags.contains(x));
    let mut sel = kept(avail, enabled, disabled, world_flags);
    let feats = |sel: &[String]| -> Vec<String> {
        let mut f: Vec<String> = Vec::new();
        for id in sel {
            if let Some(p) = avail.iter().find(|p| p.id == *id) {
                f.extend(p.features.iter().cloned());
            }
        }
        f
    };
    // Imposed flags missing: feature packs that carry them (and nothing else).
    let mut missing: Vec<String> = world_flags.iter().filter(|f| !feats(&sel).contains(f)).cloned().collect();
    for p in avail {
        if missing.is_empty() {
            break;
        }
        if p.source == Source::Feature
            && !p.features.is_empty()
            && p.features.iter().any(|f| missing.contains(f))
            && subset(&p.features)
            && !sel.contains(&p.id)
        {
            sel.push(p.id.clone());
            missing.retain(|f| !p.features.contains(f));
        }
    }
    let mut all = feats(&sel);
    all.extend(world_flags.iter().cloned());
    let features = in_registry_order(&all);
    let disabled = avail.iter().filter(|p| !sel.contains(&p.id)).map(|p| p.id.clone()).collect();
    Selection { enabled: sel, disabled, features }
}

fn in_registry_order(flags: &[String]) -> Vec<String> {
    FLAGS.iter().filter(|f| flags.iter().any(|x| x == *f)).map(|f| (*f).to_owned()).collect()
}

/// Flags of a world created with the packs `chosen` among `avail`: vanilla's and those the packs
/// ask for, in registry order.
pub fn chosen_features(avail: &[Pack], chosen: &[String]) -> Vec<String> {
    let mut all = vec![VANILLA_FLAG.to_owned()];
    all.extend(avail.iter().filter(|p| chosen.contains(&p.id)).flat_map(|p| p.features.iter().cloned()));
    in_registry_order(&all)
}

/// Choice of the packs in safe mode, like the game: the base pack and the feature packs that the
/// world's flags impose, no pack of its folder. It becomes the world's own: nothing is disabled,
/// so the next normal opening turns the packs of the folder on again.
fn safe_selection(builtin: &[Pack], world_flags: &[String]) -> Selection {
    let sel = select(builtin, &[VANILLA.to_owned()], &[], world_flags);
    Selection { disabled: Vec::new(), ..sel }
}

/// Settings read in `Data` of level.dat: (Enabled, Disabled, flags). Absent or
/// unreadable: game defaults (`vanilla` alone, none disabled, `minecraft:vanilla`).
pub fn config_of(data: Option<&Nbt>) -> (Vec<String>, Vec<String>, Vec<String>) {
    let strings = |v: Option<&Nbt>| -> Option<Vec<String>> {
        match v? {
            Nbt::List(l) => l.iter().map(|x| x.as_str().map(str::to_owned)).collect(),
            _ => None,
        }
    };
    let dp = data.and_then(|d| d.get("DataPacks"));
    let (enabled, disabled) = match (strings(dp.and_then(|d| d.get("Enabled"))), strings(dp.and_then(|d| d.get("Disabled")))) {
        (Some(e), Some(d)) => (e, d),
        _ => (vec![VANILLA.to_owned()], Vec::new()),
    };
    let flags = match strings(data.and_then(|d| d.get("enabled_features"))) {
        Some(f) if f.iter().all(|x| FLAGS.contains(&id_of(x).as_str())) => f.iter().map(|x| id_of(x)).collect(),
        _ => vec![VANILLA_FLAG.to_owned()],
    };
    (enabled, disabled, flags)
}

/// Selection written in `Data` of level.dat; each field equal to its default value is omitted.
pub fn write_config(data: &mut Nbt, sel: &Selection) {
    let list = |v: &[String]| Nbt::List(v.iter().map(|s| Nbt::String(s.clone())).collect());
    if sel.vanilla_only() && sel.disabled.is_empty() {
        crate::nbtio::remove(data, "DataPacks");
    } else {
        crate::nbtio::set(
            data,
            "DataPacks",
            Nbt::Compound(vec![("Enabled".into(), list(&sel.enabled)), ("Disabled".into(), list(&sel.disabled))]),
        );
    }
    if sel.features.len() == 1 && sel.features[0] == VANILLA_FLAG {
        crate::nbtio::remove(data, "enabled_features");
    } else {
        crate::nbtio::set(data, "enabled_features", list(&sel.features));
    }
}

/// How a world's data packs are taken at its opening.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenRules {
    /// Symbolic links the player allows (`None`: none).
    pub links: Option<&'static SymlinkRules>,
    /// Without the packs of the world's folder: opening offered after a failed one.
    pub safe_mode: bool,
}

impl OpenRules {
    pub(crate) fn links(&self) -> &'static SymlinkRules {
        static NONE: std::sync::LazyLock<SymlinkRules> = std::sync::LazyLock::new(SymlinkRules::default);
        self.links.unwrap_or(&NONE)
    }
}

/// Full opening of a world: known packs, selection, stack placed on `jar`.
pub(crate) fn open(jar: &mut Jar, world: &Path, data: Option<&Nbt>, rules: OpenRules) -> (Known, Selection) {
    let builtin = builtin(jar);
    let (mut avail, sel) = opening_choice(&builtin, world, data, rules);
    stack(jar, &avail, &sel);
    if rules.safe_mode {
        // Not chosen, but known all the same.
        avail = with_world(&builtin, world, rules.links());
    }
    (Known::new(builtin, avail, sel.enabled.clone()), sel)
}

/// The packs of a world being created, chosen by the packs enabled, disabled and the feature flags
/// given; its folder holds no link (the creation screen copies what they lead to).
pub(crate) fn open_configured(
    jar: &mut Jar,
    world: &Path,
    (enabled, disabled, flags): (Vec<String>, Vec<String>, Vec<String>),
) -> (Vec<Pack>, Selection) {
    let builtin = builtin(jar);
    let avail = with_world(&builtin, world, OpenRules::default().links());
    let sel = select(&avail, &enabled, &disabled, &flags);
    stack(jar, &avail, &sel);
    (builtin, sel)
}

/// Packs of a world and the choice its opening makes among them.
fn opening_choice(builtin: &[Pack], world: &Path, data: Option<&Nbt>, rules: OpenRules) -> (Vec<Pack>, Selection) {
    let (enabled, disabled, flags) = config_of(data);
    if rules.safe_mode {
        return (builtin.to_vec(), safe_selection(builtin, &flags));
    }
    let avail = with_world(builtin, world, rules.links());
    let sel = select(&avail, &enabled, &disabled, &flags);
    (avail, sel)
}

/// Can the game load `world` with its packs? `Err`: the log line naming what stops it. Generation
/// settings it cannot read stop it too, unless a pack gives the world its overworld. `Ok`: the backup
/// to offer first ([`backup_question`]), judged on the settings as they were read here.
pub fn check_world(data: &rc_data::VersionData, world: &Path, rules: OpenRules) -> Result<Option<Unstable>, String> {
    let level = crate::storage::read_level(world, false).ok();
    let (avail, sel) = opening_choice(&builtin_cards(), world, level.as_ref().and_then(|l| l.get("Data")), rules);
    let stack = checked_stack(data, &avail, &sel.enabled, false)?;
    let read = crate::saved_data::world_gen_settings_under(world, |settings| {
        let shipped = || crate::registries::client_jar(data).and_then(|jar| Jar::read(&jar).ok());
        let jar = match stack {
            None if names_the_games_own(settings) => None,
            None => shipped(),
            stack => stack,
        };
        jar.map_or(Ok(()), |jar| crate::world_presets::check_settings(&jar, data, settings))
    });
    let pack_overworld = || pack_dimension(&avail, &sel.enabled, crate::dims::OVERWORLD).is_some();
    match read {
        Err(why) if crate::saved_data::refuses_the_world(&why, pack_overworld) => {
            Err(format!("world generation settings: {why}"))
        }
        read => Ok(backup_question(read.ok().as_ref(), &avail, &sel.enabled)),
    }
}

/// Do these generation settings name elements of the game alone, seen without reading the jar? Only
/// its three dimensions as its noise world types write them do: a single biome, the layers of a flat
/// world or noise settings of another name are looked up.
fn names_the_games_own(settings: &Nbt) -> bool {
    let Some(Nbt::Compound(dimensions)) = settings.get("dimensions") else { return false };
    dimensions.iter().all(|(name, dimension)| {
        let generator = dimension.get("generator");
        let source = generator.and_then(|g| g.get("biome_source"));
        let id = |of: Option<&Nbt>, key: &str| of?.get(key)?.as_str().map(id_of);
        let noise = || {
            let settings = id(generator, "settings");
            id(generator, "type").as_deref() == Some("minecraft:noise")
                && id(source, "type").as_deref() == Some("minecraft:multi_noise")
                && matches!(
                    settings.as_deref(),
                    Some("minecraft:overworld" | "minecraft:large_biomes" | "minecraft:amplified")
                )
        };
        vanilla_like(name, dimension)
            && source.is_none_or(|s| s.get("biomes").is_none())
            && (name != crate::dims::OVERWORLD || noise())
    })
}

/// Can the game load a world with the packs `enabled` of `avail`, in this order (`new_world`: the
/// world creation screen, which needs a world type and a biome besides)? The game stops the whole
/// load on one unreadable registry, recipe, loot table or advancement file, and on a registry
/// left empty: other packs without the base pack never load. No pack at all is not a choice the load
/// sees: `vanilla` takes its place first ([`new_world_choice`], [`select`]). Our reading stops at the
/// JSON and at the files that can only be an object; a value wrong inside a well-formed file is only
/// seen when `pack_types` checks it (tags, clocks and timelines) or `world_presets` does (world types).
pub fn check(data: &rc_data::VersionData, avail: &[Pack], enabled: &[String], new_world: bool) -> Result<(), String> {
    checked_stack(data, avail, enabled, new_world).map(|_| ())
}

/// The pack stack [`check`] accepted; `None`: the game's own packs alone, nothing to read.
pub(crate) fn checked_stack(
    data: &rc_data::VersionData,
    avail: &[Pack],
    enabled: &[String],
    new_world: bool,
) -> Result<Option<Jar>, String> {
    if world_packs(avail, enabled).next().is_none() {
        let base = enabled.iter().any(|id| id == VANILLA);
        return if base { Ok(None) } else { Err("no pack fills the registries".into()) };
    }
    let mut jar = crate::registries::client_jar(data)
        .ok_or_else(|| "game jar not found".to_owned())
        .and_then(|j| Jar::read(&j).map_err(|e| e.to_string()))?;
    stack(&mut jar, avail, &explicit(avail, enabled, &[]));
    if let Some(bad) = unloadable_file(&jar, false) {
        return Err(format!("{bad} unreadable"));
    }
    crate::pack_types::check(&jar, data).map_err(|e| e.to_string())?;
    let filled = |dir: &str| jar.files.keys().any(|k| registry_file(k).is_some_and(|d| d == dir));
    let needed = NEVER_EMPTY.iter().chain(if new_world { &NEW_WORLD_NEVER_EMPTY[..] } else { &[] });
    match needed.into_iter().find(|d| !filled(d)) {
        Some(dir) => Err(format!("registry {dir} empty")),
        None => Ok(Some(jar)),
    }
}

/// Packs of a data pack folder among the chosen ones.
fn world_packs<'a>(avail: &'a [Pack], enabled: &'a [String]) -> impl Iterator<Item = &'a Pack> {
    enabled.iter().filter_map(|id| avail.iter().find(|p| p.id == *id && p.source == Source::World))
}

/// Folder of the registry (or of the reloaded data) a stacked file belongs to: one folder, or one
/// under `worldgen`.
fn registry_file(key: &str) -> Option<&str> {
    let path = key.strip_prefix("data/")?.split_once('/')?.1.strip_suffix(".json")?;
    let end = match path.strip_prefix("worldgen/") {
        Some(rest) => "worldgen/".len() + rest.find('/')?,
        None => path.find('/')?,
    };
    Some(&path[..end])
}

/// First file placed by a pack of the world's folder that stops the load of the game: it is not
/// JSON, or not an object where the game reads nothing else. `reload`: only the data `/reload`
/// reads again, the registries stay those of the opening.
pub(crate) fn unloadable_file(jar: &Jar, reload: bool) -> Option<&str> {
    let mut placed: Vec<&str> =
        jar.origins.iter().filter(|(_, from)| **from == StackedFrom::WorldPack).map(|(k, _)| k.as_str()).collect();
    placed.sort_unstable();
    placed.into_iter().find(|key| {
        let Some(dir) = registry_file(key) else { return false };
        let read_once = || {
            dir == "dimension"
                || REGISTRY_DIRS.contains(&dir)
                || dir.strip_prefix("worldgen/").is_some_and(|d| WORLDGEN_DIRS.contains(&d))
        };
        if !(RELOADED_DIRS.contains(&dir) || !reload && read_once()) {
            return false;
        }
        // A file the game reads and our values refuse (`is_json`) is left out by our readers.
        jar.files.get(*key).is_some_and(|b| {
            !pack_format::is_json(b) || OBJECT_DIRS.contains(&dir) && !b.trim_ascii_start().starts_with(b"{")
        })
    })
}

/// Imposed selection (`/datapack enable|disable`, `/reload`): the available `enabled` ones in
/// order, all the other available ones disabled, world flags unchanged.
pub fn explicit(avail: &[Pack], enabled: &[String], features: &[String]) -> Selection {
    let mut sel: Vec<String> = Vec::new();
    for id in enabled {
        if avail.iter().any(|p| p.id == *id) && !sel.contains(id) {
            sel.push(id.clone());
        }
    }
    let disabled = avail.iter().filter(|p| !sel.contains(&p.id)).map(|p| p.id.clone()).collect();
    Selection { enabled: sel, disabled, features: features.to_vec() }
}

/// Stacks the chosen packs, in order, in place of the jar's files. Only the JSON and `.mcfunction`
/// files `data/<namespace>/<path>` with a valid id remain.
pub(crate) fn stack(jar: &mut Jar, avail: &[Pack], sel: &Selection) {
    if sel.vanilla_only() {
        return;
    }
    let all = std::mem::take(&mut jar.files);
    let mut base = BTreeMap::new();
    let mut builtin = BTreeMap::new();
    for (k, v) in all {
        if k.starts_with(BUILTIN_DIR) {
            builtin.insert(k, v);
        } else {
            base.insert(k, v);
        }
    }
    let mut base = Some(base);
    let mut out: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
    // The pack of every file the base pack did not place (registry entries tell the clients
    // whether they may know it); a file placed again by the base pack is the base pack's.
    let mut origins: hashbrown::HashMap<String, StackedFrom> = hashbrown::HashMap::new();
    let mut generation = rc_worldgen::PackOverlay::default();
    let mut generation_files: BTreeSet<String> = BTreeSet::new();
    for id in &sel.enabled {
        let Some(p) = avail.iter().find(|p| p.id == *id) else { continue };
        let files: Vec<(String, Arc<[u8]>)> = match &p.loc {
            Loc::Vanilla => {
                let Some(b) = base.take() else { continue };
                // First of the stack (common case): the jar's files are taken as they are.
                if out.is_empty() {
                    out = b;
                    continue;
                }
                b.into_iter().collect()
            }
            Loc::Jar(prefix) => layered(p, builtin.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(prefix.as_str())).map(|(k, v)| (k[prefix.len()..].to_owned(), v.clone()))),
            Loc::Dir(dir) => layered(p, dir_files(dir, &p.overlays)),
            Loc::Zip(z) => layered(p, zip_files(z)),
        };
        // `filter` section: the files already placed by the packs below that it
        // designates disappear (tags included), not those of the pack itself.
        if let Some(f) = p.filter.as_ref().and_then(rc_data::pack_filter::filter) {
            out.retain(|k, _| !f.hides_file(k));
            origins.retain(|k, _| out.contains_key(k));
            if base.is_none() {
                generation.filters.push(f);
            }
        }
        let from = stacked_from(p);
        for (k, v) in files {
            if from.is_some() && rc_worldgen::PackOverlay::concerns(&k) {
                generation_files.insert(k.clone());
            }
            match &from {
                Some(from) if !is_tag(&k) => {
                    origins.insert(k.clone(), from.clone());
                }
                _ => {
                    origins.remove(&k);
                }
            }
            put(&mut out, k, v);
        }
    }
    generation.files = generation_files.into_iter().filter_map(|k| Some((k.clone(), out.get(&k)?.clone()))).collect();
    out.retain(|k, _| !k.ends_with(".nbt"));
    origins.retain(|k, _| !k.ends_with(".nbt"));
    jar.files = out;
    jar.origins = origins;
    jar.generation = Arc::new(generation);
}

/// The pack behind the files `p` places, unless it is the game's base pack.
fn stacked_from(p: &Pack) -> Option<StackedFrom> {
    match p.source {
        Source::BuiltIn => None,
        Source::Feature => Some(StackedFrom::FeaturePack(p.id.clone())),
        Source::World => Some(StackedFrom::WorldPack),
    }
}

/// Ids of the known packs among the chosen ones, in their order, as a server asks its clients
/// about them: the base pack as `core`, the jar's feature packs by their id (a world folder's
/// pack is never known).
pub(crate) fn known_pack_ids(avail: &[Pack], enabled: &[String]) -> Vec<String> {
    let known = |id: &String| match avail.iter().find(|p| p.id == *id)?.source {
        Source::BuiltIn => Some(crate::registries::CORE_PACK.to_owned()),
        Source::Feature => Some(id.clone()),
        Source::World => None,
    };
    enabled.iter().filter_map(known).collect()
}

/// Files of a pack (paths relative to its root) with its overlays applied: the
/// `data/` folder then each overlay in order, the last one winning.
fn layered(p: &Pack, files: impl Iterator<Item = (String, Arc<[u8]>)>) -> Vec<(String, Arc<[u8]>)> {
    let mut by_layer: Vec<BTreeMap<String, Arc<[u8]>>> = vec![BTreeMap::new(); p.overlays.len() + 1];
    for (rel, bytes) in files {
        if rel.starts_with("data/") {
            by_layer[0].insert(rel, bytes);
            continue;
        }
        for (i, o) in p.overlays.iter().enumerate() {
            if let Some(r) = rel.strip_prefix(o.as_str()).and_then(|r| r.strip_prefix('/'))
                && r.starts_with("data/")
            {
                by_layer[i + 1].insert(r.to_owned(), bytes);
                break;
            }
        }
    }
    let mut merged = BTreeMap::new();
    for l in by_layer {
        merged.extend(l);
    }
    merged.into_iter().filter(|(k, _)| keep(k)).collect()
}

/// File of a pack worth reading: JSON, functions and structure templates.
fn read_in_packs(name: &str) -> bool {
    name.ends_with(".json") || name.ends_with(".mcfunction") || (name.ends_with(".nbt") && name.contains("/structure/"))
}

/// File kept in the stack: `data/<namespace>/<path>.json|.mcfunction`, or a structure template,
/// valid id.
fn keep(key: &str) -> bool {
    let Some(rest) = key.strip_prefix("data/") else { return false };
    let Some((ns, path)) = rest.split_once('/') else { return false };
    let ns_ok = !ns.is_empty() && id_characters(ns, "_.-");
    let path_ok = id_characters(path, "_.-/");
    let template = path.starts_with("structure/") && path.ends_with(".nbt");
    ns_ok && path_ok && (path.ends_with(".json") || path.ends_with(".mcfunction") || template)
}

/// Only characters of an identifier: lower case letters, digits and `signs`.
fn id_characters(s: &str, signs: &str) -> bool {
    s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || signs.as_bytes().contains(&c))
}

/// Content of a valid tag file: `values` list of valid entries, `replace`
/// boolean if written. Otherwise `None` (file rejected).
pub(crate) fn tag_values(v: &Value) -> Option<&Vec<Value>> {
    if v.get("replace").is_some_and(|r| !r.is_boolean() && !r.is_null()) {
        return None;
    }
    v.get("values").and_then(Value::as_array).filter(|a| a.iter().all(|x| entry_of(x).is_some()))
}

fn is_tag(key: &str) -> bool {
    key.strip_prefix("data/").and_then(|r| r.split_once('/')).is_some_and(|(_, p)| p.starts_with("tags/")) && key.ends_with(".json")
}

/// Places a file on the stack: a tag is added to the one below (or replaces it
/// with `replace`), any other file replaces it. Unreadable JSON: file ignored. JSON read but
/// invalid content: file ignored, the tag exists nonetheless (empty if there is nothing below),
/// like the game which creates it before decoding its content.
fn put(out: &mut BTreeMap<String, Arc<[u8]>>, key: String, bytes: Arc<[u8]>) {
    if !is_tag(&key) {
        out.insert(key, bytes);
        return;
    }
    let Ok(new) = serde_json::from_slice::<Value>(&bytes) else {
        eprintln!("singleplayer: tag {key} unreadable, ignored");
        return;
    };
    let Some(add) = tag_values(&new) else {
        eprintln!("singleplayer: tag {key} without valid values, ignored");
        out.entry(key).or_insert_with(|| Arc::from(&br#"{"values":[]}"#[..]));
        return;
    };
    let replace = new.get("replace").and_then(Value::as_bool) == Some(true);
    let mut values: Vec<Value> = if replace {
        Vec::new()
    } else {
        out.get(&key)
            .and_then(|b| serde_json::from_slice::<Value>(b).ok())
            .and_then(|v| v.get("values").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    };
    values.extend(add.iter().cloned());
    let merged = serde_json::to_vec(&serde_json::json!({ "values": values })).unwrap_or_default();
    out.insert(key, merged.into());
}

/// Is `rel` (relative to a folder pack) a folder above those the game lists? The game lists each
/// `[<overlay>/]data/<namespace>/<registry>` or `…/tags/<registry>`, a registry being one folder,
/// or one under `worldgen`.
fn above_listed(rel: &str, overlays: &[String]) -> bool {
    let in_layer = |r: &str| {
        let mut parts = r.split('/');
        parts.next() == Some("data")
            && (parts.next().is_none()
                || matches!(
                    (parts.next(), parts.next(), parts.next()),
                    (None | Some("tags" | "worldgen"), None, None) | (Some("tags"), Some("worldgen"), None)
                ))
    };
    in_layer(rel)
        || overlays.iter().any(|o| match rel.strip_prefix(o.as_str()) {
            Some(r) => r.is_empty() || r.strip_prefix('/').is_some_and(in_layer),
            None => o.strip_prefix(rel).is_some_and(|r| r.starts_with('/')),
        })
}

/// Content of a pack's file as the game decodes it, so that every reader of the stack takes the files
/// the game takes: bytes that are not UTF-8 replaced, and a JSON file without its byte order mark. A
/// structure template is no text: its bytes as they are.
fn decoded(name: &str, bytes: &[u8]) -> Arc<[u8]> {
    if name.ends_with(".nbt") {
        return Arc::from(bytes);
    }
    let text = if name.ends_with(".json") { pack_format::json_text(bytes) } else { String::from_utf8_lossy(bytes) };
    Arc::from(text.as_bytes())
}

/// Files of a folder pack, paths relative to its root (`/` everywhere). Links as in the game: the
/// path down to a listed folder goes through them (`above_listed`: an author's namespace linked
/// into the pack is read), but from the listed folder on only real folders are entered and only
/// regular files are read, so that a loop ends. A Windows junction counts as a link here too
/// (known difference, see `rc_data::symlinks`).
fn dir_files(root: &Path, overlays: &[String]) -> std::vec::IntoIter<(String, Arc<[u8]>)> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((d, rel)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let r = format!("{rel}{name}");
            if kind.is_dir() || (kind.is_symlink() && above_listed(&r, overlays) && path.is_dir()) {
                stack.push((path, format!("{r}/")));
            } else if kind.is_file()
                && read_in_packs(&r)
                && let Ok(b) = std::fs::read(&path)
            {
                let b = decoded(&r, &b);
                out.push((r, b));
            }
        }
    }
    out.into_iter()
}

fn zip_files(path: &Path) -> std::vec::IntoIter<(String, Arc<[u8]>)> {
    let mut out = Vec::new();
    let Ok(f) = std::fs::File::open(path) else { return out.into_iter() };
    let Ok(mut z) = zip::ZipArchive::new(f) else { return out.into_iter() };
    for i in 0..z.len() {
        let Some(Ok(name)) = z.name_for_index(i).map(|n| n.map(|n| n.into_owned())) else { continue };
        if !read_in_packs(&name) {
            continue;
        }
        if let Some(v) = rc_data::pack_zip::read_entry(&mut z, i) {
            let v = decoded(&name, &v);
            out.push((name, v));
        }
    }
    out.into_iter()
}

/// File of the pack stack outside the stacked JSON (`data/<ns>/structure/<path>.nbt`).
#[derive(Debug, PartialEq)]
pub(crate) enum StackFile {
    /// Taken from the game's base pack (the caller reads its own copy).
    Base,
    Bytes(Arc<[u8]>),
}

/// Looks `key` up in the chosen packs like the game's resource manager: the top pack first (its
/// overlays, the last one first, before its `data/` folder), a pack's `filter` hiding the file
/// of every pack below it. `jar`: entry of the game's jar (built-in feature packs). Read on
/// demand, never kept: a world's datapacks can carry many large templates.
pub(crate) fn stack_file(
    avail: &[Pack],
    enabled: &[String],
    key: &str,
    jar: impl Fn(&str) -> Option<Arc<[u8]>>,
) -> Option<StackFile> {
    for id in enabled.iter().rev() {
        let Some(p) = avail.iter().find(|p| p.id == *id) else { continue };
        let mut names: Vec<String> = p.overlays.iter().rev().map(|o| format!("{o}/{key}")).collect();
        names.push(key.to_owned());
        let found = match &p.loc {
            Loc::Vanilla => return Some(StackFile::Base),
            Loc::Jar(prefix) => names.iter().find_map(|n| jar(&format!("{prefix}{n}"))),
            Loc::Dir(dir) => names.iter().find_map(|n| std::fs::read(dir.join(n)).ok().map(Arc::from)),
            Loc::Zip(z) => names.iter().find_map(|n| zip_entry(z, n).map(Arc::from)),
        };
        if let Some(b) = found {
            return Some(StackFile::Bytes(b));
        }
        if p.filter.as_ref().and_then(rc_data::pack_filter::filter).is_some_and(|f| f.hides_file(key)) {
            return None;
        }
    }
    None
}

fn zip_entry(path: &Path, name: &str) -> Option<Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let index = z.index_for_name(name)?;
    rc_data::pack_zip::read_entry(&mut z, index)
}

/// Tag entry: id (without `#`), reference to a tag, required.
struct Entry {
    id: String,
    tag: bool,
    required: bool,
}

fn entry_of(v: &Value) -> Option<Entry> {
    let (s, required) = match v {
        Value::String(s) => (s.as_str(), true),
        Value::Object(o) => {
            let required = o.get("required").filter(|r| !r.is_null());
            (o.get("id")?.as_str()?, required.map_or(Some(true), Value::as_bool)?)
        }
        _ => return None,
    };
    let (tag, id) = match s.strip_prefix('#') {
        Some(t) => (true, t),
        None => (false, s),
    };
    // An id that is not one refuses the whole file, like in the game.
    Some(Entry { id: crate::pack_check::id(id)?, tag, required })
}

/// Entries of other registries a tag file cannot do without: the optional ones and the other tags
/// left aside.
pub(crate) fn required_elements(tag: &Value) -> impl Iterator<Item = String> {
    let entries = tag_values(tag).into_iter().flatten().filter_map(entry_of);
    entries.filter(|e| e.required && !e.tag).map(|e| e.id)
}

/// Tags resolved like the game: each tag flattened (references followed, duplicates
/// removed, first kept); a missing required element (`exists` false) or a required tag
/// that is absent, refused or not yet built makes the whole tag refused (log); a
/// missing optional entry is skipped. `raw`: tag → stacked `values` list.
///
/// Build order of the game: graph of references between tags, required edges of
/// all the tags first then optional ones, each discarded if it would close a cycle;
/// then depth-first traversal (dependencies before the tag) and a single build per
/// tag, each reference read in the tags already built. An optional
/// reference that closed a cycle is therefore skipped, and the tag that the other depends on in a
/// required way is built first. The game walks a hash table; we walk the sorted
/// names: the only difference, when several edges of the same kind close the same cycle, is which one
/// is discarded (difference reported in mission G3-F03).
pub fn resolve_tags<T: Clone + PartialEq>(
    raw: &BTreeMap<String, &[Value]>,
    exists: &dyn Fn(&str) -> Option<T>,
) -> BTreeMap<String, Vec<T>> {
    let entries: BTreeMap<&str, Vec<Option<Entry>>> =
        raw.iter().map(|(n, v)| (n.as_str(), v.iter().map(entry_of).collect())).collect();
    // Does `to` reach `from`? (Marked traversal: same answer as the game's recursion, without
    // looping back on a tag that cites itself.)
    fn reaches(deps: &BTreeMap<String, Vec<String>>, to: &str, from: &str, seen: &mut Vec<String>) -> bool {
        if seen.iter().any(|s| s == to) {
            return false;
        }
        seen.push(to.to_owned());
        deps.get(to).is_some_and(|d| d.iter().any(|x| x == from) || d.iter().any(|x| reaches(deps, x, from, seen)))
    }
    let mut deps: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for required in [true, false] {
        for (name, list) in &entries {
            for e in list.iter().flatten().filter(|e| e.tag && e.required == required) {
                // Target without dependency (common case): no cycle possible, except itself.
                let cyclic = deps.contains_key(&e.id) && reaches(&deps, &e.id, name, &mut Vec::new());
                let d = deps.entry((*name).to_owned()).or_default();
                if !cyclic && !d.contains(&e.id) {
                    d.push(e.id.clone());
                }
            }
        }
    }
    fn visit<'a>(
        name: &'a str,
        deps: &'a BTreeMap<String, Vec<String>>,
        seen: &mut std::collections::BTreeSet<&'a str>,
        order: &mut Vec<&'a str>,
    ) {
        if !seen.insert(name) {
            return;
        }
        for d in deps.get(name).into_iter().flatten() {
            visit(d, deps, seen, order);
        }
        order.push(name);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut order = Vec::new();
    for name in entries.keys() {
        visit(name, &deps, &mut seen, &mut order);
    }
    let mut out: BTreeMap<String, Vec<T>> = BTreeMap::new();
    for name in order {
        let Some(list) = entries.get(name) else { continue };
        let mut vals: Vec<T> = Vec::new();
        let mut missing = Vec::new();
        for (e, v) in list.iter().zip(raw[name].iter()) {
            let Some(e) = e else {
                missing.push(v.to_string());
                continue;
            };
            let found = if e.tag {
                out.get(&e.id).map(|ids| {
                    for i in ids {
                        if !vals.contains(i) {
                            vals.push(i.clone());
                        }
                    }
                })
            } else {
                exists(&e.id).map(|i| {
                    if !vals.contains(&i) {
                        vals.push(i);
                    }
                })
            };
            if found.is_none() && e.required {
                missing.push(if e.tag { format!("#{}", e.id) } else { e.id.clone() });
            }
        }
        if missing.is_empty() {
            out.insert(name.to_owned(), vals);
        } else {
            eprintln!("singleplayer: tag {name} refused, missing references: {}", missing.join(", "));
        }
    }
    out
}

/// `values` lists of the tags `data/<namespace>/tags/<folder>/**.json` of the stack, by name.
pub(crate) fn raw_tags(jar: &Jar, dir: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (name, bytes) in &jar.files {
        let Some(rest) = name.strip_prefix("data/") else { continue };
        let Some((ns, path)) = rest.split_once('/') else { continue };
        let Some(t) = path.strip_prefix("tags/").and_then(|p| p.strip_prefix(dir)).and_then(|p| p.strip_prefix('/')) else {
            continue;
        };
        let Some(t) = t.strip_suffix(".json") else { continue };
        // Invalid content: empty tag (the stack, `put`, already brought it back to this case).
        if let Ok(v) = serde_json::from_slice::<Value>(bytes) {
            out.push((format!("{ns}:{t}"), Value::Array(tag_values(&v).cloned().unwrap_or_default())));
        }
    }
    out
}

/// Backup copy offered when opening a world with unstable settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unstable {
    /// Old "customized" world (`legacy_custom_options`).
    Customized,
    /// Experimental settings: non-vanilla dimensions, or registry data coming from a pack
    /// of the world.
    Experimental,
}

impl Unstable {
    /// Suffix of the `selectWorld.backupQuestion.*` / `backupWarning.*` keys.
    pub fn key(self) -> &'static str {
        match self {
            Unstable::Customized => "customized",
            Unstable::Experimental => "experimental",
        }
    }
}

/// Folders of the data read again by `/reload`, whose unreadable file stops the load.
const RELOADED_DIRS: [&str; 8] = [
    "loot_table",
    "predicate",
    "context_float_provider",
    "context_int_provider",
    "item_modifier",
    "slot_source",
    "advancement",
    "recipe",
];

/// Folders whose files can only be JSON objects.
const OBJECT_DIRS: [&str; 6] = ["recipe", "advancement", "loot_table", "dimension", "dimension_type", "worldgen/biome"];

/// Registries the game refuses to leave empty.
const NEVER_EMPTY: [&str; 13] = [
    "wolf_variant",
    "wolf_sound_variant",
    "pig_variant",
    "pig_sound_variant",
    "frog_variant",
    "cat_variant",
    "cat_sound_variant",
    "cow_variant",
    "cow_sound_variant",
    "chicken_variant",
    "chicken_sound_variant",
    "zombie_nautilus_variant",
    "painting_variant",
];

/// Those the world creation screen needs besides.
const NEW_WORLD_NEVER_EMPTY: [&str; 2] = ["worldgen/world_preset", "worldgen/biome"];

/// Folders of the registries under `worldgen`.
const WORLDGEN_DIRS: [&str; 17] = [
    "biome",
    "block_state_provider",
    "carver",
    "density_function",
    "feature",
    "flat_level_generator_preset",
    "material_condition",
    "material_rule",
    "multi_noise_biome_source_parameter_list",
    "noise",
    "noise_settings",
    "placed_feature",
    "processor_list",
    "structure",
    "structure_set",
    "template_pool",
    "world_preset",
];

/// Folders of the registries loaded from the packs with the world, outside `worldgen/…` (all counted).
const REGISTRY_DIRS: [&str; 36] = [
    "dimension_type",
    "chat_type",
    "trim_pattern",
    "trim_material",
    "trial_spawner",
    "wolf_variant",
    "wolf_sound_variant",
    "pig_variant",
    "pig_sound_variant",
    "frog_variant",
    "cat_variant",
    "cat_sound_variant",
    "cow_variant",
    "cow_sound_variant",
    "sulfur_cube_archetype",
    "chicken_variant",
    "chicken_sound_variant",
    "zombie_nautilus_variant",
    "painting_variant",
    "damage_type",
    "banner_pattern",
    "enchantment",
    "enchantment_provider",
    "jukebox_song",
    "instrument",
    "test_environment",
    "test_instance",
    "dialog",
    "world_clock",
    "timeline",
    "villager_trade",
    "trade_set",
    "decorated_pot_pattern",
    "block_transformer",
    "block_sound_set",
    "dispense_behavior",
];

/// Dimensions provided by the game.
const BUILTIN_DIMS: [&str; 3] = ["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end"];

/// Does the game offer a backup before opening a world of these `settings` with the packs `enabled` of
/// `avail`, and which one? Like it does:
/// old customized world, otherwise unstable settings — a dimension that does not have the vanilla
/// shape (type, generator, biome source; extra dimension), or a registry entry
/// (world generation, variants, enchantments…) coming from a `datapacks` folder pack the opening
/// chooses (only the game's packs are deemed stable; feature ones too). Settings that cannot be read
/// (`None`) give no dimension: the world is made of those of its packs.
fn backup_question(settings: Option<&Nbt>, avail: &[Pack], enabled: &[String]) -> Option<Unstable> {
    if settings.is_some_and(|d| d.get("legacy_custom_options").is_some()) {
        return Some(Unstable::Customized);
    }
    let none = Nbt::Compound(Vec::new());
    let dimensions = settings.and_then(|d| d.get("dimensions")).unwrap_or(&none);
    (unstable_dimensions(dimensions, avail, enabled) || unstable_data(avail, enabled)).then_some(Unstable::Experimental)
}

/// Do the `dimensions` of a world's settings make them experimental? Each one is judged unless a
/// chosen pack replaces it; one of the game's brought by neither makes the settings unstable.
pub fn unstable_dimensions(dimensions: &Nbt, avail: &[Pack], enabled: &[String]) -> bool {
    let Nbt::Compound(dims) = dimensions else { return false };
    let replaced = |k: &str| pack_dimension(avail, enabled, k).is_some();
    dims.iter().any(|(k, d)| !vanilla_like(k, d) && !(BUILTIN_DIMS.contains(&k.as_str()) && replaced(k)))
        || BUILTIN_DIMS.iter().any(|b| !dims.iter().any(|(k, _)| k == b) && !replaced(b))
}

/// Do the packs `enabled` of `avail` make a world's settings experimental on their own: registry
/// data of a pack of the folder, or one of the game's dimensions given another shape?
pub fn unstable_data(avail: &[Pack], enabled: &[String]) -> bool {
    world_packs(avail, enabled).any(registry_data)
        || BUILTIN_DIMS.iter().any(|k| pack_dimension(avail, enabled, k).is_some_and(|d| !vanilla_like(k, &d)))
}

/// One of the game's dimensions as the chosen packs of the folder give it (an unreadable file: an
/// empty dimension, which the load refuses anyway).
fn pack_dimension(avail: &[Pack], enabled: &[String], key: &str) -> Option<Nbt> {
    let file = format!("data/minecraft/dimension/{}.json", key.strip_prefix("minecraft:")?);
    let folder: Vec<String> = world_packs(avail, enabled).map(|p| p.id.clone()).collect();
    match stack_file(avail, &folder, &file, |_| None)? {
        StackFile::Bytes(b) => Some(pack_format::meta_json(&b).map_or(Nbt::Compound(Vec::new()), |v| crate::recipes::json_to_nbt(&v))),
        StackFile::Base => None,
    }
}

/// Vanilla-shaped dimension: normal world (surface or caves type; noise biome source
/// only with the normal world's parameter set), the game's Nether and End.
fn vanilla_like(key: &str, d: &Nbt) -> bool {
    let s = |n: Option<&Nbt>| n.and_then(Nbt::as_str).map(id_of);
    let ty = s(d.get("type"));
    let generator = d.get("generator");
    let gen_type = s(generator.and_then(|g| g.get("type")));
    let settings = s(generator.and_then(|g| g.get("settings")));
    let source = generator.and_then(|g| g.get("biome_source"));
    let source_type = s(source.and_then(|b| b.get("type")));
    let preset = s(source.and_then(|b| b.get("preset")));
    let noise = gen_type.as_deref() == Some("minecraft:noise");
    match key {
        "minecraft:overworld" => {
            matches!(ty.as_deref(), Some("minecraft:overworld" | "minecraft:overworld_caves"))
                && (source_type.as_deref() != Some("minecraft:multi_noise")
                    || preset.as_deref() == Some("minecraft:overworld"))
        }
        "minecraft:the_nether" => {
            ty.as_deref() == Some("minecraft:the_nether")
                && noise
                && settings.as_deref() == Some("minecraft:nether")
                && source_type.as_deref() == Some("minecraft:multi_noise")
                && preset.as_deref() == Some("minecraft:nether")
        }
        "minecraft:the_end" => {
            ty.as_deref() == Some("minecraft:the_end")
                && noise
                && settings.as_deref() == Some("minecraft:end")
                && source_type.as_deref() == Some("minecraft:the_end")
        }
        _ => false,
    }
}

/// Does the pack bring registry data (`data/` folder or an applicable
/// overlay)? Only the file names are read, through the same links as [`dir_files`].
fn registry_data(p: &Pack) -> bool {
    let is_registry = |rel: &str| {
        let rest = rel.strip_prefix("data/").or_else(|| {
            p.overlays.iter().find_map(|o| rel.strip_prefix(o.as_str()).and_then(|r| r.strip_prefix("/data/")))
        });
        let Some((ns, path)) = rest.and_then(|r| r.split_once('/')) else { return false };
        if !path.ends_with(".json") {
            return false;
        }
        if let Some(dim) = path.strip_prefix("dimension/") {
            let key = format!("{ns}:{}", dim.trim_end_matches(".json"));
            return !BUILTIN_DIMS.contains(&key.as_str());
        }
        path.strip_prefix("worldgen/").is_some_and(|r| r.contains('/'))
            || REGISTRY_DIRS.iter().any(|d| path.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
    };
    match &p.loc {
        Loc::Dir(dir) => {
            let mut stack = vec![(dir.clone(), String::new())];
            while let Some((d, rel)) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let Ok(kind) = e.file_type() else { continue };
                    let r = format!("{rel}{}", e.file_name().to_string_lossy());
                    if kind.is_dir() || (kind.is_symlink() && above_listed(&r, &p.overlays) && e.path().is_dir()) {
                        stack.push((e.path(), format!("{r}/")));
                    } else if kind.is_file() && is_registry(&r) {
                        return true;
                    }
                }
            }
            false
        }
        Loc::Zip(z) => {
            let Ok(f) = std::fs::File::open(z) else { return false };
            let Ok(a) = zip::ZipArchive::new(f) else { return false };
            a.file_names().any(|n| n.is_ok_and(|n| is_registry(&n)))
        }
        Loc::Vanilla | Loc::Jar(_) => false,
    }
}

#[cfg(test)]
mod tests_ecarts_m31;
#[cfg(test)]
mod tests_ecarts_sh02;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn pack(id: &str, source: Source, features: &[&str]) -> Pack {
        Pack {
            id: id.into(),
            source,
            description: Value::String(String::new()),
            features: features.iter().map(|s| (*s).to_owned()).collect(),
            compat: Compat::Compatible,
            overlays: Vec::new(),
            filter: None,
            loc: Loc::Vanilla,
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    fn c(v: Vec<(&str, Nbt)>) -> Nbt {
        Nbt::Compound(v.into_iter().map(|(k, x)| (k.to_owned(), x)).collect())
    }

    fn st(v: &str) -> Nbt {
        Nbt::String(v.into())
    }

    fn dim(ty: &str, generator: &str, settings: &str, source: Nbt) -> Nbt {
        c(vec![
            ("type", st(ty)),
            ("generator", c(vec![("type", st(generator)), ("settings", st(settings)), ("biome_source", source)])),
        ])
    }

    fn vanilla_dims() -> Vec<(&'static str, Nbt)> {
        let mn = |p: &str| c(vec![("type", st("minecraft:multi_noise")), ("preset", st(p))]);
        vec![
            ("minecraft:overworld", dim("minecraft:overworld", "minecraft:noise", "minecraft:overworld", mn("minecraft:overworld"))),
            ("minecraft:the_nether", dim("minecraft:the_nether", "minecraft:noise", "minecraft:nether", mn("minecraft:nether"))),
            (
                "minecraft:the_end",
                dim("minecraft:the_end", "minecraft:noise", "minecraft:end", c(vec![("type", st("minecraft:the_end"))])),
            ),
        ]
    }

    /// Test world: generation settings (`settings`, a seed added) and `Data` of level.dat.
    fn world(dir: &Path, mut settings: Nbt, data: Nbt) {
        crate::nbtio::set(&mut settings, "seed", Nbt::Long(1));
        let enc = |n: Nbt| crate::nbtio::gzip(&crate::nbtio::encode_root(&n));
        std::fs::create_dir_all(dir.join("data").join("minecraft")).expect("folder");
        // Without its version, the file would be read as one of 1.12.2, like in the game.
        let settings = c(vec![("DataVersion", Nbt::Int(rc_datafix::CURRENT_VERSION)), ("data", settings)]);
        std::fs::write(dir.join("data/minecraft/world_gen_settings.dat"), enc(settings)).expect("dat");
        std::fs::write(dir.join("level.dat"), enc(c(vec![("Data", data)]))).expect("dat");
    }

    /// Copy offered on opening like the game: old customized world, non-vanilla dimension,
    /// registry entry of an enabled world pack; nothing for a vanilla world nor for
    /// a pack of functions alone or not enabled.
    #[test]
    fn backup_question_like_the_game() {
        let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-backupq-{}", std::process::id())));
        let config = |on: &[&str], off: &[&str]| {
            let list = |v: &[&str]| Nbt::List(v.iter().map(|x| st(x)).collect());
            c(vec![("DataPacks", c(vec![("Enabled", list(on)), ("Disabled", list(off))]))])
        };
        let enabled = |v: &[&str]| config(v, &[]);
        let backup_question = |w: &Path| {
            let level = crate::storage::read_level(w, false).ok();
            let level = level.as_ref().and_then(|l| l.get("Data"));
            let (avail, sel) = opening_choice(&builtin_cards(), w, level, OpenRules::default());
            backup_question(crate::saved_data::world_gen_settings(w).ok().as_ref(), &avail, &sel.enabled)
        };
        let plain = root.join("vanilla");
        world(&plain, c(vec![("dimensions", c(vanilla_dims()))]), c(vec![]));
        assert_eq!(backup_question(&plain), None);

        let extra = root.join("extra");
        let mut dims = vanilla_dims();
        dims.push(("mod:mine", dims[0].1.clone()));
        world(&extra, c(vec![("dimensions", c(dims))]), c(vec![]));
        assert_eq!(backup_question(&extra), Some(Unstable::Experimental));

        let params = root.join("params");
        let mut dims = vanilla_dims();
        dims[0].1 = dim("minecraft:overworld", "minecraft:noise", "minecraft:overworld", c(vec![("type", st("minecraft:multi_noise"))]));
        world(&params, c(vec![("dimensions", c(dims))]), c(vec![]));
        assert_eq!(backup_question(&params), Some(Unstable::Experimental), "biome parameters written in full");

        let old = root.join("old");
        world(&old, c(vec![("dimensions", c(vanilla_dims())), ("legacy_custom_options", st("{}"))]), c(vec![]));
        assert_eq!(backup_question(&old), Some(Unstable::Customized));

        let meta = br#"{"pack":{"description":"x","pack_format":1}}"#;
        let packed = root.join("packed");
        world(&packed, c(vec![("dimensions", c(vanilla_dims()))]), enabled(&["vanilla", "file/p"]));
        let p = packed.join("datapacks").join("p");
        std::fs::create_dir_all(p.join("data/x/function")).expect("folder");
        std::fs::write(p.join("pack.mcmeta"), meta).expect("meta");
        std::fs::write(p.join("data/x/function/f.mcfunction"), b"say hi").expect("function");
        assert_eq!(backup_question(&packed), None, "functions alone: stable");
        std::fs::create_dir_all(p.join("data/x/worldgen/biome")).expect("folder");
        std::fs::write(p.join("data/x/worldgen/biome/b.json"), b"{}").expect("biome");
        assert_eq!(backup_question(&packed), Some(Unstable::Experimental));
        world(&packed, c(vec![("dimensions", c(vanilla_dims()))]), config(&["vanilla"], &["file/p"]));
        assert_eq!(backup_question(&packed), None, "pack disabled");
        // Neither chosen nor disabled: the opening takes it.
        world(&packed, c(vec![("dimensions", c(vanilla_dims()))]), enabled(&["vanilla"]));
        assert_eq!(backup_question(&packed), Some(Unstable::Experimental), "new pack");

        // End missing from the settings: unstable, unless an enabled world pack brings it (the old
        // code only judged the dimensions present).
        let no_end = root.join("no_end");
        let dims: Vec<_> = vanilla_dims().into_iter().take(2).collect();
        world(&no_end, c(vec![("dimensions", c(dims.clone()))]), enabled(&["vanilla", "file/e"]));
        assert_eq!(backup_question(&no_end), Some(Unstable::Experimental), "End missing");
        let e = no_end.join("datapacks").join("e");
        std::fs::create_dir_all(e.join("data/minecraft/dimension")).expect("folder");
        std::fs::write(e.join("pack.mcmeta"), meta).expect("meta");
        let end = |source: &str| {
            let source = serde_json::json!({ "type": source });
            let noise = serde_json::json!({ "type": "noise", "settings": "end", "biome_source": source });
            serde_json::json!({ "type": "the_end", "generator": noise }).to_string()
        };
        let end_file = e.join("data/minecraft/dimension/the_end.json");
        std::fs::write(&end_file, end("minecraft:the_end")).expect("dimension");
        assert_eq!(backup_question(&no_end), None, "End brought by a world pack");
        world(&no_end, c(vec![("dimensions", c(dims))]), config(&["vanilla"], &["file/e"]));
        assert_eq!(backup_question(&no_end), Some(Unstable::Experimental), "pack disabled");
        // The pack's dimension replaces the saved one, and is judged in its place.
        world(&no_end, c(vec![("dimensions", c(vanilla_dims()))]), enabled(&["vanilla", "file/e"]));
        assert_eq!(backup_question(&no_end), None, "same End as the game's");
        std::fs::write(&end_file, end("minecraft:fixed")).expect("dimension");
        assert_eq!(backup_question(&no_end), Some(Unstable::Experimental), "End of another shape");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn repo() -> Vec<Pack> {
        let mut v = vec![
            pack("vanilla", Source::BuiltIn, &["minecraft:vanilla"]),
            pack("trade_rebalance", Source::Feature, &["minecraft:trade_rebalance"]),
            pack("minecart_improvements", Source::Feature, &["minecraft:minecart_improvements"]),
            pack("file/a", Source::World, &[]),
            pack("file/b", Source::World, &["minecraft:trade_rebalance"]),
        ];
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    #[test]
    fn new_world_packs_are_added_and_feature_packs_stay_off() {
        let sel = select(&repo(), &s(&["vanilla"]), &s(&[]), &s(&["minecraft:vanilla"]));
        // file/a new: added automatically; file/b asks for a missing flag: not loaded.
        assert_eq!(sel.enabled, s(&["vanilla", "file/a"]));
        assert_eq!(sel.disabled, s(&["file/b", "minecart_improvements", "trade_rebalance"]));
        assert_eq!(sel.features, s(&["minecraft:vanilla"]));
    }

    #[test]
    fn experiments_union_flags_and_force_their_pack() {
        // World created with the trade rebalance, pack absent from Enabled: imposed.
        let flags = s(&["minecraft:vanilla", "minecraft:trade_rebalance"]);
        let sel = select(&repo(), &s(&["vanilla"]), &s(&["file/a", "file/b"]), &flags);
        assert_eq!(sel.enabled, s(&["vanilla", "trade_rebalance"]));
        assert_eq!(sel.features, flags);
        // Flag already brought by a world pack added automatically: nothing imposed.
        let sel = select(&repo(), &s(&["vanilla"]), &s(&["file/a"]), &flags);
        assert_eq!(sel.enabled, s(&["vanilla", "file/b"]));
        assert_eq!(sel.features, flags);
        // Chosen pack with a flag missing from the world: removed.
        let sel = select(&repo(), &s(&["vanilla", "file/b"]), &s(&["file/a"]), &s(&["minecraft:vanilla"]));
        assert_eq!(sel.enabled, s(&["vanilla"]));
    }

    #[test]
    fn order_of_enabled_is_kept_and_empty_falls_back_to_vanilla() {
        let sel = select(&repo(), &s(&["file/a", "missing", "vanilla"]), &s(&["file/b"]), &s(&["minecraft:vanilla"]));
        assert_eq!(sel.enabled, s(&["file/a", "vanilla"]));
        let sel = select(&repo(), &s(&[]), &s(&["file/a", "file/b", "vanilla"]), &s(&["minecraft:vanilla"]));
        assert_eq!(sel.enabled, s(&["vanilla"]));
    }

    #[test]
    fn config_defaults_and_write_back_omit_defaults() {
        let (e, d, f) = config_of(None);
        assert_eq!((e, d, f), (s(&["vanilla"]), s(&[]), s(&["minecraft:vanilla"])));
        let mut data = Nbt::Compound(Vec::new());
        let sel = Selection { enabled: s(&["vanilla"]), disabled: Vec::new(), features: s(&["minecraft:vanilla"]) };
        write_config(&mut data, &sel);
        assert!(data.get("DataPacks").is_none() && data.get("enabled_features").is_none());
        let sel = Selection {
            enabled: s(&["vanilla", "trade_rebalance"]),
            disabled: s(&["file/a"]),
            features: s(&["minecraft:vanilla", "minecraft:trade_rebalance"]),
        };
        write_config(&mut data, &sel);
        assert_eq!(config_of(Some(&data)), (sel.enabled.clone(), sel.disabled.clone(), sel.features.clone()));
    }

    #[test]
    fn meta_needs_a_description_and_known_flags() {
        assert!(parse_meta(br#"{"pack":{"pack_format":129}}"#).is_none());
        assert!(parse_meta(br#"{"pack":{"description":"x"},"features":{"enabled":["minecraft:nope"]}}"#).is_none());
        let m = parse_meta(br#"{"pack":{"description":"x","min_format":129,"max_format":129},"features":{"enabled":["trade_rebalance"]}}"#).unwrap();
        assert_eq!(m.features, s(&["minecraft:trade_rebalance"]));
        let m = parse_meta(
            br#"{"pack":{"description":"x"},"overlays":{"entries":[
                {"directory":"old","formats":[10,20]},
                {"directory":"now","formats":129,"min_format":129,"max_format":[129,5]},
                {"directory":"later","formats":[130,200],"min_format":[130],"max_format":200}]}}"#,
        )
        .unwrap();
        assert_eq!(m.overlays, s(&["now"]));
        assert!(parse_meta(br#"{"pack":{"description":"x"},"overlays":{"entries":[{"directory":"a","min_format":3}]}}"#).is_none());
    }

    #[test]
    fn stack_replaces_files_merges_tags_and_applies_overlays() {
        let mut jar = Jar {
            files: [
                ("data/minecraft/recipe/a.json", r#"{"v":0}"#),
                ("data/minecraft/tags/block/t.json", r#"{"values":["minecraft:stone"]}"#),
                ("data/minecraft/tags/block/u.json", r#"{"values":["minecraft:dirt"]}"#),
                ("data/minecraft/datapacks/trade_rebalance/data/minecraft/recipe/a.json", r#"{"v":1}"#),
                ("data/minecraft/datapacks/trade_rebalance/data/minecraft/tags/block/t.json", r#"{"values":["minecraft:sand"]}"#),
                ("data/minecraft/datapacks/trade_rebalance/now/data/minecraft/recipe/b.json", r#"{"v":2}"#),
                ("data/minecraft/datapacks/trade_rebalance/data/minecraft/tags/block/u.json", r#"{"replace":true,"values":["minecraft:gravel"]}"#),
            ]
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Arc::from(v.as_bytes())))
            .collect(),
            origins: Default::default(),
            generation: Default::default(),
        };
        let mut tr = pack("trade_rebalance", Source::Feature, &["minecraft:trade_rebalance"]);
        tr.loc = Loc::Jar(format!("{BUILTIN_DIR}trade_rebalance/"));
        tr.overlays = s(&["now"]);
        let avail = vec![tr, pack("vanilla", Source::BuiltIn, &["minecraft:vanilla"])];
        let sel = Selection { enabled: s(&["vanilla", "trade_rebalance"]), disabled: Vec::new(), features: Vec::new() };
        stack(&mut jar, &avail, &sel);
        let get = |k: &str| serde_json::from_slice::<Value>(&jar.files[k]).unwrap();
        assert_eq!(get("data/minecraft/recipe/a.json")["v"], 1);
        assert_eq!(get("data/minecraft/recipe/b.json")["v"], 2);
        assert_eq!(get("data/minecraft/tags/block/t.json")["values"], serde_json::json!(["minecraft:stone", "minecraft:sand"]));
        assert_eq!(get("data/minecraft/tags/block/u.json")["values"], serde_json::json!(["minecraft:gravel"]));
        assert!(!jar.files.keys().any(|k| k.starts_with(BUILTIN_DIR)));
        // Origins: the feature pack's files are its own, a merged tag none, the base's unnamed.
        let from_feature = Some(&StackedFrom::FeaturePack("trade_rebalance".into()));
        assert_eq!(jar.origins.get("data/minecraft/recipe/a.json"), from_feature);
        assert_eq!(jar.origins.get("data/minecraft/recipe/b.json"), from_feature);
        assert_eq!(jar.origins.get("data/minecraft/tags/block/t.json"), None);
        assert_eq!(jar.origins.len(), 2, "only the files the feature pack placed: {:?}", jar.origins);
        // Reverse order: the base pack goes on top, and the file is the base pack's again.
        let mut jar2 = Jar { files: [("data/minecraft/datapacks/trade_rebalance/data/minecraft/recipe/a.json".to_owned(), Arc::from(&br#"{"v":1}"#[..])), ("data/minecraft/recipe/a.json".to_owned(), Arc::from(&br#"{"v":0}"#[..]))].into_iter().collect(), origins: Default::default(), generation: Default::default() };
        let sel = Selection { enabled: s(&["trade_rebalance", "vanilla"]), disabled: Vec::new(), features: Vec::new() };
        stack(&mut jar2, &avail, &sel);
        assert_eq!(serde_json::from_slice::<Value>(&jar2.files["data/minecraft/recipe/a.json"]).unwrap()["v"], 0);
        assert!(jar2.origins.is_empty(), "the base pack's file on top: {:?}", jar2.origins);
    }

    /// The known packs a server asks about: the base pack as `core`, the chosen feature packs by
    /// id, in the selection's order; a world folder's pack never. Fails on the code before (the
    /// base pack alone was asked); sabotage verified (failure): the feature packs left out.
    #[test]
    fn known_packs_are_the_base_and_the_chosen_feature_packs() {
        let avail = vec![
            pack("vanilla", Source::BuiltIn, &["minecraft:vanilla"]),
            pack("trade_rebalance", Source::Feature, &["minecraft:trade_rebalance"]),
            pack("redstone_experiments", Source::Feature, &["minecraft:redstone_experiments"]),
            pack("file/mine", Source::World, &[]),
        ];
        let enabled = s(&["vanilla", "file/mine", "trade_rebalance"]);
        assert_eq!(known_pack_ids(&avail, &enabled), s(&["core", "trade_rebalance"]));
        assert_eq!(known_pack_ids(&avail, &s(&["vanilla"])), s(&["core"]));
    }

    #[test]
    fn nested_tags_resolve_with_cycles_and_required_entries() {
        let vals = |j: &str| serde_json::from_str::<Value>(j).unwrap().as_array().unwrap().clone();
        let a = vals(r##"["t:f", "#t:b", "t:f"]"##);
        let b = vals(r##"["t:g", {"id":"#t:none","required":false}, {"id":"t:missing","required":false}]"##);
        let c = vals(r##"["#t:d"]"##);
        let d = vals(r##"["#t:c"]"##);
        let e = vals(r##"["t:missing"]"##);
        let f = vals(r##"["#t:e", "t:f"]"##);
        let raw: BTreeMap<String, &[Value]> = [("t:a", &a), ("t:b", &b), ("t:c", &c), ("t:d", &d), ("t:e", &e), ("t:uses_e", &f)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.as_slice()))
            .collect();
        let exists = |id: &str| (id == "t:f" || id == "t:g").then(|| id.to_owned());
        let r = resolve_tags(&raw, &exists);
        assert_eq!(r["t:a"], s(&["t:f", "t:g"]));
        assert_eq!(r["t:b"], s(&["t:g"]));
        // Cycle c <-> d, required element missing, tag depending on a refused one: refused.
        for k in ["t:c", "t:d", "t:e", "t:uses_e"] {
            assert!(!r.contains_key(k), "{k}");
        }
        // Cycle closed by an optional reference: it is discarded, the tag cited in a
        // required way is built first (whatever the order of the names).
        let opt_z = vals(r##"[{"id":"#t:z","required":false}, "t:f"]"##);
        let req_a = vals(r##"["#t:a"]"##);
        let opt_a = vals(r##"[{"id":"#t:a","required":false}, "t:f"]"##);
        let req_z = vals(r##"["#t:z"]"##);
        for (va, vz) in [(&opt_z, &req_a), (&req_z, &opt_a)] {
            let raw: BTreeMap<String, &[Value]> =
                [("t:a", va), ("t:z", vz)].into_iter().map(|(k, v)| (k.to_owned(), v.as_slice())).collect();
            let r = resolve_tags(&raw, &exists);
            assert_eq!(r.get("t:a").map(Vec::as_slice), Some(&s(&["t:f"])[..]));
            assert_eq!(r.get("t:z").map(Vec::as_slice), Some(&s(&["t:f"])[..]));
        }
        // Tag citing itself, cited by another: refused.
        let selfref = vals(r##"["#t:s", "t:f"]"##);
        let user = vals(r##"["#t:s"]"##);
        let raw: BTreeMap<String, &[Value]> =
            [("t:s", &selfref), ("t:u", &user)].into_iter().map(|(k, v)| (k.to_owned(), v.as_slice())).collect();
        assert!(resolve_tags(&raw, &exists).is_empty());
    }

    /// Link to a folder; on Windows without the right to make one, a junction, which counts as a
    /// link here. `false`: neither is possible.
    pub(super) fn link_dir(target: &Path, link: &Path) -> bool {
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(target, link).is_ok() || {
            // The command reads `/` as an option.
            let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J", &native(link), &native(target)])
                .output()
                .is_ok_and(|o| o.status.success())
        };
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(not(any(windows, unix)))]
        let made = false;
        made
    }

    /// Links of a folder pack: followed above the folders the game lists (namespace, `tags`,
    /// `worldgen`, overlay), not from a listed folder on, where a folder outside the pack brings
    /// no file and a loop back to the pack's own folder repeats none.
    #[test]
    fn folder_pack_links_are_followed_only_above_the_listed_folders() {
        let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-links-{}", std::process::id())));
        let (pack, outside) = (root.join("p"), root.join("outside"));
        let file = |p: PathBuf| {
            std::fs::create_dir_all(p.parent().expect("parent")).expect("folder");
            std::fs::write(p, b"{}").expect("file");
        };
        file(pack.join("data/x/recipe/a.json"));
        file(outside.join("ns/recipe/b.json"));
        file(outside.join("ns/tags/item/c.json"));
        file(outside.join("tags/block/d.json"));
        file(outside.join("tags/real/worldgen/biome/e.json"));
        file(outside.join("ov/data/x/recipe/f.json"));
        file(outside.join("listed/g.json"));
        std::fs::create_dir_all(pack.join("data/y/tags")).expect("folder");
        std::fs::create_dir_all(pack.join("data/x/worldgen")).expect("folder");
        let links = [
            // Followed.
            (outside.join("ns"), "data/linked"),
            (outside.join("tags"), "data/x/tags"),
            (outside.join("tags/real/worldgen"), "data/y/tags/worldgen"),
            (outside.join("tags/real/worldgen"), "data/y/worldgen"),
            (outside.join("ov"), "ov"),
            // Not followed: a listed folder, below one, an overlay that is not applied.
            (outside.join("listed"), "data/x/loot_table"),
            (outside.join("listed"), "data/x/worldgen/biome"),
            (outside.join("listed"), "data/x/recipe/sub"),
            (pack.join("data"), "data/x/recipe/loop"),
            (outside.join("ov"), "other"),
        ];
        for (target, link) in &links {
            if !link_dir(target, &pack.join(link)) {
                eprintln!("links not allowed here: test skipped");
                return;
            }
        }
        let mut names: Vec<String> = dir_files(&pack, &["ov".to_owned()]).map(|(k, _)| k).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "data/linked/recipe/b.json",
                "data/linked/tags/item/c.json",
                "data/x/recipe/a.json",
                "data/x/tags/block/d.json",
                "data/x/tags/real/worldgen/biome/e.json",
                "data/y/tags/worldgen/biome/e.json",
                "data/y/worldgen/biome/e.json",
                "ov/data/x/recipe/f.json",
            ]
        );
    }

    /// An archive entry declaring a size beyond what memory can hold (zip64, 2^63 bytes) reserves
    /// nothing of that size: reading the pack neither panics nor aborts.
    #[test]
    fn zip_entry_declared_size_is_not_reserved() {
        let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-zip64-{}", std::process::id())));
        let (name, body, huge) = (b"a.json", b"{}", 1u64 << 63);
        let mut crc = flate2::Crc::new();
        crc.update(body);
        let extra = |w: &mut Vec<u8>| {
            w.extend_from_slice(&1u16.to_le_bytes());
            w.extend_from_slice(&16u16.to_le_bytes());
            w.extend_from_slice(&huge.to_le_bytes());
            w.extend_from_slice(&(body.len() as u64).to_le_bytes());
        };
        // Version 4.5, no flag, stored, 1 January 2020, CRC, sizes in the zip64 field.
        let common = |w: &mut Vec<u8>| {
            for v in [45u16, 0, 0, 0, 0x5021] {
                w.extend_from_slice(&v.to_le_bytes());
            }
            w.extend_from_slice(&crc.sum().to_le_bytes());
            w.extend_from_slice(&u32::MAX.to_le_bytes());
            w.extend_from_slice(&u32::MAX.to_le_bytes());
            w.extend_from_slice(&(name.len() as u16).to_le_bytes());
            w.extend_from_slice(&20u16.to_le_bytes());
        };
        let mut z = Vec::new();
        z.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut z);
        z.extend_from_slice(name);
        extra(&mut z);
        z.extend_from_slice(body);
        let cd = z.len() as u32;
        z.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        z.extend_from_slice(&45u16.to_le_bytes());
        common(&mut z);
        z.extend_from_slice(&[0; 14]); // comment length, disk, internal and external attributes, offset 0
        z.extend_from_slice(name);
        extra(&mut z);
        let cd_len = z.len() as u32 - cd;
        z.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        for v in [0u16, 0, 1, 1] {
            z.extend_from_slice(&v.to_le_bytes());
        }
        z.extend_from_slice(&cd_len.to_le_bytes());
        z.extend_from_slice(&cd.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        std::fs::create_dir_all(&root).expect("folder");
        let path = root.join("p.zip");
        std::fs::write(&path, &z).expect("archive");
        let a = zip::ZipArchive::new(std::fs::File::open(&path).expect("open")).expect("archive read");
        assert_eq!(a.decompressed_size(), Some(u128::from(huge)), "the archive is read with its declared size");
        let files: Vec<(String, Arc<[u8]>)> = zip_files(&path).collect();
        assert!(files.iter().all(|(k, b)| k == "a.json" && &b[..] == body), "{files:?}");
    }
}
