//! Conversion of saved data written by an older version of the game (`docs/specs/datafix.md`).
//!
//! Every saved file carries the data version it was written with (`DataVersion`). A file of an
//! older version is brought to the current one by applying, in order, every rule of a newer
//! version ([`chain`], [`ranges`]). Each rule targets one kind of data (an item stack, a block
//! entity, a chunk...) wherever it lies in the file: the map of nested data ([`map`]) says, per
//! version, where every kind holds the others, and [`walk`] visits them. A file whose conversion
//! fails, or needs tables of the installed game that are not to be had, is left untouched and
//! reported ([`Outcome::Failed`], [`Outcome::TooOld`]), so that its reader keeps it as it is on the
//! disk rather than loading or overwriting a misread copy.

mod chain;
mod kind;
mod map;
mod ranges;
mod tables;
mod walk;

use rc_proto::nbt::Nbt;

pub use kind::Kind;

/// Data version written by the game this crate converts to.
pub const CURRENT_VERSION: i32 = rc_data::game::DATA_VERSION;

/// Last version whose conversion rules are written here. While it is behind [`CURRENT_VERSION`],
/// no older file is brought up to date ([`converts`]): marked current without the missing rules, a
/// chunk would lose what they rename.
pub const RULES_UP_TO: i32 = 5023;

/// Can a file or a world of version `from` be read by this game, converted if it is older?
pub fn converts(from: i32) -> bool {
    from >= CURRENT_VERSION || RULES_UP_TO >= CURRENT_VERSION
}

/// Last version of the game's world file moves: a world whose `level.dat` is older needs its
/// files reorganised before its data can be converted ("upgrade and play"), a newer one opens
/// with "play" and has its data converted as it is read.
pub const LATEST_FILE_FIX: i32 = 4899;

/// A world whose `level.dat` was written before [`LATEST_FILE_FIX`] has files to move first.
pub fn requires_file_fixing(level_data_version: i32) -> bool {
    // The game counts every version before its first file move as 0.
    let as_file_fix_version = if level_data_version < 4772 { 0 } else { level_data_version };
    as_file_fix_version < LATEST_FILE_FIX
}

/// The saved files the game converts, each with the version assumed when it carries none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// The `Data` compound of `level.dat`.
    Level,
    /// The `Data` compound of `level.dat`, read for the world list only.
    LevelSummary,
    /// A file of `players/data`.
    Player,
    /// A chunk of a `region` file.
    Chunk,
    /// A chunk of an `entities` file.
    EntityChunk,
    /// A chunk of a `poi` file.
    PoiChunk,
    /// The saved hotbars (`hotbar.nbt`).
    Hotbar,
    /// A structure template (`.nbt`).
    Structure,
    /// A player's statistics.
    Stats,
    /// A player's advancements.
    Advancements,
    /// The client's options (`options.txt`, as key/value strings).
    Options,
    /// The client's debug screen profile.
    DebugProfile,
    /// World generation settings taken out of an old `level.dat` (the game's file moves).
    WorldGenSettings,
    /// A file of `data` (saved data of the world).
    SavedData(SavedData),
}

/// The world's saved data files (`data/<name>.dat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SavedData {
    CommandStorage,
    CustomBossEvents,
    EnderDragonFight,
    GameRules,
    Tickets,
    MapData,
    MapIndex,
    Raids,
    RandomSequences,
    ScheduledEvents,
    Scoreboard,
    Stopwatches,
    StructureFeatureIndices,
    WanderingTrader,
    Weather,
    WorldBorder,
    WorldClocks,
    WorldGenSettings,
}

impl FileKind {
    /// Version of a file of this kind that carries none, as each of the game's readers assumes.
    pub fn default_version(self) -> i32 {
        match self {
            FileKind::PoiChunk => 1945,
            FileKind::Hotbar | FileKind::Stats | FileKind::Advancements | FileKind::SavedData(_) => 1343,
            FileKind::Structure => 500,
            FileKind::Options => 0,
            FileKind::DebugProfile => 4649,
            FileKind::Level
            | FileKind::LevelSummary
            | FileKind::Player
            | FileKind::Chunk
            | FileKind::EntityChunk
            | FileKind::WorldGenSettings => -1,
        }
    }

    /// The kind of data at the root of such a file.
    pub fn root_kind(self) -> Kind {
        match self {
            FileKind::Level => Kind::Level,
            FileKind::LevelSummary => Kind::LevelSummary,
            FileKind::Player => Kind::Player,
            FileKind::Chunk => Kind::Chunk,
            FileKind::EntityChunk => Kind::EntityChunk,
            FileKind::PoiChunk => Kind::PoiChunk,
            FileKind::Hotbar => Kind::Hotbar,
            FileKind::Structure => Kind::Structure,
            FileKind::Stats => Kind::Stats,
            FileKind::Advancements => Kind::Advancements,
            FileKind::Options => Kind::Options,
            FileKind::DebugProfile => Kind::DebugProfile,
            FileKind::WorldGenSettings => Kind::WorldGenSettings,
            FileKind::SavedData(d) => Kind::SavedData(d),
        }
    }

    /// The client's two files and the settings of a world hold neither blocks nor items.
    fn holds_game_data(self) -> bool {
        !matches!(self, FileKind::Options | FileKind::DebugProfile | FileKind::LevelSummary)
    }
}

/// The data version a file says it was written with: its `DataVersion`, or the kind's default.
pub fn data_version(root: &Nbt, kind: FileKind) -> i32 {
    data_version_or(root, kind.default_version())
}

/// [`data_version`], with another version for a file that carries none: the game's file moves
/// count saved data without a version as older than any (-1), not as 1343.
pub fn data_version_or(root: &Nbt, default: i32) -> i32 {
    ranges::int_or(root, "DataVersion", default)
}

/// What [`upgrade`] did to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Already at the current version: untouched.
    Current,
    /// Written by a newer version: untouched (the game reads it as it is).
    Newer(i32),
    /// Converted from this version; its `DataVersion` is now the one converted to.
    Upgraded(i32),
    /// From before 1.13, and the tables its conversion reads are not to be had from the installed
    /// game, or the rules of the last versions are not written ([`converts`]): untouched, to be kept
    /// as it is on the disk.
    TooOld(i32),
    /// Its data stopped the conversion, like the game's: untouched, to be kept as it is on the
    /// disk. The game goes on without it (a new chunk over the old one, no player...).
    Failed(Failure),
}

/// Where a conversion stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    /// Version the file was written with.
    pub from: i32,
    /// Version and step of the rule that could not apply.
    pub version: i32,
    pub step: i32,
    /// What the data had wrong.
    pub reason: &'static str,
}

/// For the log: where the conversion stopped, and why.
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Failure { from, version, step, reason } = self;
        write!(f, "data of version {from} not converted at {version}.{step}: {reason}")
    }
}

impl Outcome {
    /// The data can be read as current data (it is, or it was converted).
    pub fn readable(self) -> bool {
        matches!(self, Outcome::Current | Outcome::Upgraded(_) | Outcome::Newer(_))
    }
}

/// What a chunk's conversion is told about where the chunk lives (the game injects it into the
/// chunk during the conversion and removes it afterwards).
#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    /// The dimension's identifier (`minecraft:overworld`...).
    pub dimension: Option<&'a str>,
    /// The identifier of the dimension's chunk generator type, when it has one.
    pub generator: Option<&'a str>,
}

/// Brings `root` (a file of `kind`) from the version it carries to [`CURRENT_VERSION`].
pub fn upgrade(kind: FileKind, root: &mut Nbt, context: &Context<'_>) -> Outcome {
    let from = data_version(root, kind);
    upgrade_from(kind, root, from, context)
}

/// [`upgrade`] of a file whose version was read elsewhere (`options.txt` keeps it as a string).
pub fn upgrade_from(kind: FileKind, root: &mut Nbt, from: i32, context: &Context<'_>) -> Outcome {
    if !converts(from) && kind.holds_game_data() {
        return Outcome::TooOld(from);
    }
    upgrade_to(kind, root, from, CURRENT_VERSION, context)
}

/// Brings `root` from version `from` to version `to` only, as the game's file moves do
/// ([`Outcome::Current`] and [`Outcome::Newer`] are then relative to `to`).
pub fn upgrade_to(kind: FileKind, root: &mut Nbt, from: i32, to: i32, context: &Context<'_>) -> Outcome {
    if from == to {
        return Outcome::Current;
    }
    if from > to {
        return Outcome::Newer(from);
    }
    let needs_tables = from <= tables::NEEDED_UNTIL && kind.holds_game_data();
    if needs_tables && tables::tables().is_none() {
        return Outcome::TooOld(from);
    }
    let mut converted = root.clone();
    match chain::apply(kind.root_kind(), &mut converted, from, to, context) {
        Ok(true) => *root = converted,
        // The game logs an error and takes the data as they are for current ones.
        Ok(false) => {}
        Err(failure) => return Outcome::Failed(failure),
    }
    // The options file keeps its version as a `version` string, written by its own reader.
    if kind != FileKind::Options {
        ranges::set(root, "DataVersion", Nbt::Int(to));
    }
    Outcome::Upgraded(from)
}

#[cfg(test)]
mod tests;
