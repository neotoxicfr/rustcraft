//! The files a world keeps beside its chunks, its players' data and `level.dat` (`data`,
//! `players/stats`, `players/advancements`): one reading for all of them, which brings them to the
//! current data version. The game leaves each at the version its content was last changed in, so an
//! up-to-date world holds older ones.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rc_datafix::{FileKind, Outcome, SavedData};
use rc_proto::nbt::Nbt;

use crate::{Error, nbtio};

/// Files that could not be converted (see [`Outcome::TooOld`]), met by [`read`], and their data version:
/// the world does not open without those read at its opening ([`refuse_kept`]), and nothing is written
/// over them ([`is_kept`]).
static KEPT: Mutex<BTreeMap<PathBuf, i32>> = Mutex::new(BTreeMap::new());

fn kept() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, i32>> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the file at `path` is to stay as it is on the disk.
pub(crate) fn is_kept(path: &Path) -> bool {
    kept().contains_key(path)
}

/// `world` is about to be opened: which of its files are to stay is found again as they are read. Its
/// folder may no longer hold those of its last opening (world deleted, and another made in its place).
pub(crate) fn forget_kept(world: &Path) {
    kept().retain(|path, _| !path.starts_with(world));
}

/// `world` is opening and its files are read: it does not go on with the values of a new world in the
/// place of those of a file that could not be converted.
pub(crate) fn refuse_kept(world: &Path) -> Result<(), Error> {
    let kept = kept();
    let Some((path, version)) = kept.iter().find(|(path, _)| path.starts_with(world)) else { return Ok(()) };
    Err(Error::Refused(format!(
        "{} is of data version {version}: open the world first with the official game {}",
        path.display(),
        rc_data::game::VERSION
    )))
}

/// Root compound of a saved data file, at the current data version. `None`: no file, or, like in the
/// game, one that is damaged or whose conversion fails, which only reaches the log: the world goes
/// on without it and its next save takes its place. A file whose conversion lacks the tables of the
/// game ([`Outcome::TooOld`]) is not read either, but stays on the disk.
pub(crate) fn read(path: &Path, kind: SavedData) -> Option<Nbt> {
    kept().remove(path);
    let mut root = match nbtio::read_dat(path) {
        Ok(root) => root,
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("singleplayer: saved data unreadable: {e}");
            return None;
        }
    };
    let kind = FileKind::SavedData(kind);
    let from = rc_datafix::data_version(&root, kind);
    match nbtio::upgrade_from(kind, &mut root, from, &Default::default()) {
        Outcome::Current | Outcome::Newer(_) | Outcome::Upgraded(_) => Some(root),
        Outcome::Failed(failure) => {
            eprintln!("singleplayer: saved data unreadable: {}: {failure}", path.display());
            None
        }
        // The only rule the map counter ever goes through (1.13) puts it under `data`, where that of a
        // later version already is. Left unread, it would give the new maps the numbers of the old ones.
        Outcome::TooOld(_) if kind == FileKind::SavedData(SavedData::MapIndex) => {
            if matches!(root.get("data"), Some(Nbt::Compound(_))) {
                return Some(root);
            }
            Some(Nbt::Compound(vec![("data".into(), root)]))
        }
        Outcome::TooOld(version) => {
            eprintln!("singleplayer: {}: data version {version} not read, left as it is", path.display());
            kept().insert(path.to_owned(), version);
            None
        }
    }
}

/// Text of a player's statistics or advancements (`kind`, read at `path`) at the current data
/// version; a text that is no JSON is given back, for its reader to say so. An error: the file could
/// not be converted, and the player does not enter the world, for it would be written over at the
/// next save.
pub(crate) fn current_json(kind: FileKind, path: &Path, text: Vec<u8>) -> Result<Vec<u8>, Error> {
    let Ok(version) = rc_data::ordered_json::top_number(&text, "DataVersion") else { return Ok(text) };
    let from = version.map_or_else(|| kind.default_version(), |v| v as i32);
    if from >= rc_datafix::CURRENT_VERSION {
        return Ok(text);
    }
    let Ok(entries) = serde_json::from_slice::<rc_data::ordered_json::Entries>(&text) else { return Ok(text) };
    let field = |(name, v): (String, serde_json::Value)| {
        let json = rc_worldgen::json::parse(&v.to_string()).ok()?;
        Some((name, crate::newworld::json_to_nbt(&json)))
    };
    let mut root = Nbt::Compound(entries.into_unique().into_iter().filter_map(field).collect());
    if kind == FileKind::Advancements {
        // Every other field is an advancement.
        nbtio::remove(&mut root, "DataVersion");
    }
    match nbtio::upgrade_from(kind, &mut root, from, &Default::default()) {
        Outcome::Current | Outcome::Newer(_) | Outcome::Upgraded(_) => Ok(json_text(&root).into_bytes()),
        Outcome::Failed(failure) => {
            Err(Error::PlayerProgressNotConverted { path: path.to_owned(), failure: Box::new(failure) })
        }
        Outcome::TooOld(version) => Err(Error::Refused(format!(
            "player with statistics or advancements of data version {version}: enter the world first with the \
             official game {}",
            rc_data::game::VERSION
        ))),
    }
}

/// A compound as JSON, its fields in their order (that of a player's advancements says which was
/// started first).
fn json_text(root: &Nbt) -> String {
    let Nbt::Compound(fields) = root else { return "{}".into() };
    let field = |(name, v): &(String, Nbt)| {
        format!("{}:{}", serde_json::Value::from(name.as_str()), rc_client::world_types::nbt_json(v))
    };
    format!("{{{}}}", fields.iter().map(field).collect::<Vec<_>>().join(","))
}

/// Generation settings of a world (the `data` of `data/minecraft/world_gen_settings.dat`), of which
/// this is the one reading. Like the game: brought to this version as they are read; and whole, or
/// not at all. [`Error::Refused`]: they list dimensions, but no
/// overworld that can be read ([`refuses_the_world`]).
pub fn world_gen_settings(world: &Path) -> Result<Nbt, Error> {
    world_gen_settings_under(world, |_| Ok(()))
}

/// [`world_gen_settings`] of a world about to open: `named` checks what they name against its packs
/// (`world_presets::check_settings`). An overworld lost that way refuses the world whatever else is
/// wrong with them.
pub(crate) fn world_gen_settings_under(
    world: &Path,
    named: impl FnOnce(&Nbt) -> Result<(), Error>,
) -> Result<Nbt, Error> {
    let path = world.join("data").join("minecraft").join("world_gen_settings.dat");
    let told = |why: &str| format!("{}: {why}", path.display());
    let unread = |why: &str| Error::Format(told(why));
    let mut root = nbtio::read_dat(&path)?;
    let kind = FileKind::SavedData(SavedData::WorldGenSettings);
    let from = rc_datafix::data_version(&root, kind);
    match nbtio::upgrade_from(kind, &mut root, from, &Default::default()) {
        Outcome::Current | Outcome::Newer(_) | Outcome::Upgraded(_) => {}
        Outcome::Failed(failure) => return Err(unread(&failure.to_string())),
        Outcome::TooOld(version) => return Err(Error::Refused(told(&format!("data version {version} not read")))),
    }
    let settings = root.get("data").cloned().ok_or_else(|| unread("no data"))?;
    let Some(Nbt::Compound(dimensions)) = settings.get("dimensions") else { return Err(unread("no dimensions")) };
    let overworld = dimensions.iter().find(|(name, _)| name == crate::dims::OVERWORLD);
    let (name, dimension) = overworld.ok_or_else(|| Error::Refused(told("no overworld")))?;
    check_dimension(name, dimension).map_err(|why| Error::Refused(told(&why)))?;
    named(&settings)?;
    nbtio::int(&settings, "seed").ok_or_else(|| unread("no seed"))?;
    dimensions.iter().try_for_each(|(name, d)| check_dimension(name, d)).map_err(|why| unread(&why))?;
    Ok(settings)
}

/// Do generation settings that could not be read, for the reason `why`, refuse the world? In their
/// place the game takes a random seed and the dimensions of the data packs, which need an overworld;
/// but it does not get there when the settings list dimensions without a readable overworld.
pub(crate) fn refuses_the_world(why: &Error, pack_overworld: impl FnOnce() -> bool) -> bool {
    matches!(why, Error::Refused(_)) || !pack_overworld()
}

/// Do structures generate under these settings? A file that says nothing of it lets them.
pub(crate) fn generates_structures(settings: &Nbt) -> bool {
    nbtio::int(settings, "generate_structures") != Some(0)
}

/// A dimension of a world's settings without its type, or whose generator or biome source is unknown
/// or lacks its settings, cannot be read. What it names is checked against the packs elsewhere
/// (`world_presets::check_settings`).
fn check_dimension(name: &str, dimension: &Nbt) -> Result<(), String> {
    let field = |of: &'static str, value: Option<&'_ Nbt>| {
        value.map(|_| ()).ok_or_else(|| format!("dimension {name} without {of}"))
    };
    field("type", dimension.get("type"))?;
    let generator = dimension.get("generator");
    field("generator", generator)?;
    let part = |key: &str| generator.and_then(|g| g.get(key));
    // Closed lists of the game (no pack adds to them), whose namespace may be left out.
    let kind = |v: Option<&Nbt>| v.and_then(|v| v.get("type")?.as_str()).map(crate::packs::id_of);
    match kind(generator).as_deref() {
        Some("minecraft:noise") => {
            field("generator settings", part("settings"))?;
            let source = kind(part("biome_source"));
            let known = ["fixed", "multi_noise", "checkerboard", "the_end"];
            if !source.as_deref().and_then(|s| s.strip_prefix("minecraft:")).is_some_and(|s| known.contains(&s)) {
                return Err(format!("dimension {name}: unknown biome source {source:?}"));
            }
            Ok(())
        }
        Some("minecraft:flat") => field("generator settings", part("settings")),
        Some("minecraft:debug") => Ok(()),
        other => Err(format!("dimension {name}: unknown generator {other:?}")),
    }
}
