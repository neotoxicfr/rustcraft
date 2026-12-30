//! Creation of a new world ("Create New World" screen): `level.dat`, generation settings
//! (`data/minecraft/world_gen_settings.dat`, from the jar's presets), modified game
//! rules, then spawn point searched like the game (noise origin chunk, spiral
//! of 11 × 11 chunks, first block with a full top face outside a fluid). The generated chunks
//! for the search are written: the first load reads them back.

use std::path::Path;
use std::sync::Arc;

use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use rc_worldgen::chunkgen::GenSpec;
use rc_worldgen::decor_blocks::{Blocks, Dir};
use rc_worldgen::decor_region::{DecoChunk, Hm};
use rc_worldgen::json::Json;

use crossbeam_channel::Receiver;

use crate::Error;
use crate::chunk::DATA_VERSION;
use crate::generation::{Out, Worker};
use crate::nbtio;
use crate::region::{RegionFile, local_index, region_name};

/// World type (`worldgen/world_preset` presets of the jar).
#[derive(Debug, Clone, PartialEq)]
pub enum Preset {
    Normal,
    Flat,
    LargeBiomes,
    Amplified,
    /// A single biome at the surface (biome identifier).
    SingleBiome(String),
    Debug,
    /// Any other type, by its identifier: one of a data pack.
    Named(String),
    /// Dimensions already settled on the creation screen (`dimensions` of the generation settings).
    Dimensions(Nbt),
}

impl Preset {
    /// The world type `id` as the packs of the world define it, without any setting of its own.
    pub fn from_id(id: &str) -> Preset {
        let plain = [Preset::Normal, Preset::Flat, Preset::LargeBiomes, Preset::Amplified, Preset::Debug];
        plain.into_iter().find(|p| p.id() == id).unwrap_or_else(|| Preset::Named(id.to_owned()))
    }

    fn id(&self) -> &str {
        match self {
            Preset::Normal => "minecraft:normal",
            Preset::Flat => "minecraft:flat",
            Preset::LargeBiomes => "minecraft:large_biomes",
            Preset::Amplified => "minecraft:amplified",
            Preset::SingleBiome(_) => "minecraft:single_biome_surface",
            Preset::Debug => "minecraft:debug_all_block_states",
            Preset::Named(id) => id,
            Preset::Dimensions(_) => "dimensions chosen",
        }
    }
}

/// Choices of the creation screen.
#[derive(Debug, Clone)]
pub struct NewWorld {
    /// Displayed name (`LevelName`).
    pub name: String,
    pub seed: i64,
    pub preset: Preset,
    /// Settings of the custom flat world (`settings` compound of the flat generator), otherwise those of the preset.
    pub flat_settings: Option<Nbt>,
    /// 0 survival, 1 creative, 2 adventure, 3 spectator.
    pub game_mode: i32,
    pub hardcore: bool,
    /// `peaceful`, `easy`, `normal`, `hard`.
    pub difficulty: String,
    pub allow_commands: bool,
    pub generate_structures: bool,
    pub bonus_chest: bool,
    /// Changed rules (`minecraft:<name>` → value: byte 0/1 or integer).
    pub game_rules: Vec<(String, Nbt)>,
}

impl NewWorld {
    /// Default settings of the screen (survival, normal, structures, random seed).
    pub fn new(name: &str) -> NewWorld {
        NewWorld {
            name: name.to_owned(),
            seed: seed_from_text(""),
            preset: Preset::Normal,
            flat_settings: None,
            game_mode: 0,
            hardcore: false,
            difficulty: "normal".into(),
            allow_commands: false,
            generate_structures: true,
            bonus_chest: false,
            game_rules: Vec::new(),
        }
    }
}

/// Seed from the screen field, like the game: empty → random; 64-bit integer, in the decimal
/// digits of any script → itself; otherwise the Java string hash of the text (31·h + c, on 32
/// bits, extended).
pub fn seed_from_text(text: &str) -> i64 {
    let t = rc_text::java_trim(text);
    if t.is_empty() {
        let n = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
        let mut x = (n as u64) ^ 0x9e37_79b9_7f4a_7c15;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        return x as i64;
    }
    let ascii_digit = |c| rc_text::decimal_digit(c).and_then(|d| char::from_digit(d, 10)).unwrap_or(c);
    if let Ok(v) = t.chars().map(ascii_digit).collect::<String>().parse::<i64>() {
        return v;
    }
    let mut h: i32 = 0;
    for c in t.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(i32::from(c));
    }
    i64::from(h)
}

pub(crate) fn json_to_nbt(j: &Json) -> Nbt {
    match j {
        Json::Null => Nbt::Compound(Vec::new()),
        Json::Bool(b) => Nbt::Byte(i8::from(*b)),
        Json::Num(s) => match s.parse::<i32>() {
            Ok(v) => Nbt::Int(v),
            Err(_) => s.parse::<i64>().map(Nbt::Long).unwrap_or_else(|_| Nbt::Double(s.parse().unwrap_or(0.0))),
        },
        Json::Tag(n) => (**n).clone(),
        Json::Str(s) => Nbt::String(s.clone()),
        Json::Arr(a) => Nbt::List(a.iter().map(json_to_nbt).collect()),
        Json::Obj(m) => Nbt::Compound(m.iter().map(|(k, v)| (k.to_owned(), json_to_nbt(v))).collect()),
    }
}

fn s(v: &str) -> Nbt {
    Nbt::String(v.to_owned())
}

/// Data packs chosen on the creation screen, those of a folder already in the world's `datapacks`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChosenPacks {
    /// Identifiers, in the order they are stacked.
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
    /// Feature flags enabled.
    pub features: Vec<String>,
}

impl Default for ChosenPacks {
    fn default() -> Self {
        let (enabled, disabled, features) = crate::packs::config_of(None);
        ChosenPacks { enabled, disabled, features }
    }
}

/// Creates the world in `dir` (new or empty folder). The game jar and the reports of the data generator
/// must be present (as for playing singleplayer).
pub fn create_world(dir: &Path, data: &Arc<VersionData>, w: &NewWorld) -> Result<(), Error> {
    create_world_with_packs(dir, data, w, ChosenPacks::default())
}

/// [`create_world`] under data packs: its world type, its dimensions and the terrain of the spawn
/// search are those of the chosen packs. Recording the choice in `level.dat` is left to the caller.
pub fn create_world_with_packs(
    dir: &Path,
    data: &Arc<VersionData>,
    w: &NewWorld,
    packs: ChosenPacks,
) -> Result<(), Error> {
    if dir.join("level.dat").exists() {
        return Err(Error::Refused(format!("{}: a world already exists", dir.display())));
    }
    if crate::world_upgrade::was_cut_in(dir) {
        // Its `level.dat` is gone, not the world: it is in the folder beside this one.
        return Err(Error::Refused(format!("{}: the upgrade of this world was interrupted", dir.display())));
    }
    let jar = crate::registries::client_jar(data).ok_or_else(|| Error::Refused("game jar not found".into()))?;
    let mut stacked = crate::registries::Jar::read(&jar)?;
    let (_, chosen) = crate::packs::open_configured(&mut stacked, dir, (packs.enabled, packs.disabled, packs.features));
    crate::pack_types::check_files(&stacked)?;
    let mut regs = crate::registries::load_jar(&stacked, data);
    if !chosen.vanilla_only() {
        crate::pack_types::check_tags(&stacked, &regs)?;
        crate::world_presets::check(&stacked, data)?;
    }
    let types_data = crate::pack_types::in_force(data.clone(), &mut regs)?;
    // Held until the server of this world takes them: the spawn search and the server find them again.
    let world_data = kept_world_data(data, &stacked.generation);
    let read_type = || match &world_data {
        Some(wd) => wd.pack.json("world_preset", w.preset.id()),
        None => rc_worldgen::data::DataPack::from_jar(&jar).and_then(|mut pack| {
            pack.apply(&stacked.generation)?;
            pack.json("world_preset", w.preset.id())
        }),
    };
    let mut dims = match &w.preset {
        Preset::Dimensions(chosen) => chosen.clone(),
        _ => {
            let preset = read_type().map_err(|e| Error::Format(e.to_string()))?;
            crate::world_presets::dimensions_of(&json_to_nbt(&preset))
        }
    };
    if dims.get("minecraft:overworld").is_none() {
        return Err(Error::Format("world type without overworld".into()));
    }
    if let Some(ow) = nbtio::get_mut(&mut dims, "minecraft:overworld").and_then(|o| nbtio::get_mut(o, "generator")) {
        if let Preset::SingleBiome(b) = &w.preset
            && let Some(src) = nbtio::get_mut(ow, "biome_source")
        {
            nbtio::set(src, "biome", s(b));
        }
        if let Some(f) = &w.flat_settings
            && ow.get("type").and_then(Nbt::as_str) == Some("minecraft:flat")
        {
            nbtio::set(ow, "settings", f.clone());
        }
    }
    let wgs = Nbt::Compound(vec![
        ("seed".into(), Nbt::Long(w.seed)),
        ("generate_structures".into(), Nbt::Byte(i8::from(w.generate_structures))),
        ("bonus_chest".into(), Nbt::Byte(i8::from(w.bonus_chest))),
        ("dimensions".into(), dims.clone()),
    ]);
    write_generation_settings(dir, wgs)?;
    let data_dir = dir.join("data").join("minecraft");
    let overworld = "minecraft:overworld";
    let dimension_pack = crate::datapack::DataPack::dimensions_from_jar(&stacked);
    let mut settings = crate::dims::GenSettings::read(dir).with_pack_dimensions(&dimension_pack);
    settings.packs = stacked.generation.clone();
    // The spawn search builds the main one.
    crate::generation::check_dimensions(data, dir, &settings, &dimension_pack, (overworld, None))?;
    let spec = settings.spec(overworld).map(|(spec, _)| spec);
    let debug = matches!(spec, Some(GenSpec::Debug));
    let mut game_rules = w.game_rules.clone();
    if debug {
        // Debug world: nothing moves nor blows up (set after the chosen rules, like the game).
        for rule in ["advance_weather", "advance_time", "spawn_wandering_traders", "tnt_explodes"] {
            let rule = format!("minecraft:{rule}");
            game_rules.retain(|(k, _)| *k != rule);
            game_rules.push((rule, Nbt::Byte(0)));
        }
        // Clock of the main world brought to noon.
        if let Some(noon) = time_marker(&jar, overworld, "minecraft:noon") {
            let clock = Nbt::Compound(vec![("total_ticks".into(), Nbt::Long(noon))]);
            let clocks = Nbt::Compound(vec![
                ("data".into(), Nbt::Compound(vec![(overworld.into(), clock)])),
                ("DataVersion".into(), Nbt::Int(DATA_VERSION)),
            ]);
            write_dat(&data_dir.join("world_clocks.dat"), &clocks)?;
        }
    }
    if !game_rules.is_empty() {
        let rules = Nbt::Compound(vec![
            ("DataVersion".into(), Nbt::Int(DATA_VERSION)),
            ("data".into(), Nbt::Compound(game_rules)),
        ]);
        write_dat(&data_dir.join("game_rules.dat"), &rules)?;
    }
    let spawn = match spec {
        Some(GenSpec::Debug) => {
            if let Some(wd) = world_data {
                keep_new_world(dir, GenSpec::Debug, w.seed, wd, None);
            }
            [0, 80, 0]
        }
        None => [0, 80, 0],
        Some(_) => {
            let height = settings.height(data, &dimension_pack, overworld);
            find_spawn(dir, &types_data, &regs, &settings, height, w.bonus_chest)?
        }
    };
    write_dat(&dir.join("level.dat"), &level_dat(w, spawn, debug))?;
    Ok(())
}

/// Generation data kept from the creation of a world to its opening
/// (`RUSTCRAFT_OPT_KEEP_NEW_WORLD_DATA`); `None`: switch off or data unreadable (the old path then
/// reports the error where it always did).
fn kept_world_data(
    data: &VersionData,
    packs: &Arc<rc_worldgen::PackOverlay>,
) -> Option<Arc<rc_worldgen::chunkgen::WorldData>> {
    if !crate::generation::command_generators::keep_new_world_data() {
        return None;
    }
    crate::generation::world_data(data, packs).ok()
}

/// Leaves the main world's generation data (and generator) for the server that opens the world.
fn keep_new_world(
    dir: &Path,
    spec: GenSpec,
    seed: i64,
    wd: Arc<rc_worldgen::chunkgen::WorldData>,
    generator: Option<crate::generation::command_generators::BuiltGenerator>,
) {
    crate::generation::command_generators::keep_new_world(dir, "minecraft:overworld", spec, seed, wd, generator);
}

/// Instant when a new clock (at 0) reaches the marker `marker` of a jar timeline, as
/// the `time set` command brings it: the marker if it is not already there, otherwise 0.
fn time_marker(jar: &Path, clock: &str, marker: &str) -> Option<i64> {
    use serde_json::Value;
    let index = rc_data::jar::index(jar).ok()?;
    for (name, blob) in index.with_prefix("data/") {
        let Some((_, path)) = name["data/".len()..].split_once('/') else { continue };
        if !path.starts_with("timeline/") {
            continue;
        }
        let Ok(t) = serde_json::from_slice::<Value>(blob.as_bytes()) else { continue };
        if t.get("clock").and_then(Value::as_str) != Some(clock) {
            continue;
        }
        let Some(m) = t.get("time_markers").and_then(|m| m.get(marker)) else { continue };
        let ticks = m.as_i64().or_else(|| m.get("ticks").and_then(Value::as_i64)).unwrap_or(0);
        let period = t.get("period_ticks").and_then(Value::as_i64).filter(|p| *p > 0);
        let occurs = period.map_or(ticks == 0, |p| ticks.rem_euclid(p) == 0);
        return Some(if occurs { 0 } else { ticks });
    }
    None
}

/// Writes `settings` as the generation settings of the world `dir`.
pub(crate) fn write_generation_settings(dir: &Path, settings: Nbt) -> Result<(), Error> {
    let folder = dir.join("data").join("minecraft");
    std::fs::create_dir_all(&folder).map_err(|e| Error::io(&folder, e))?;
    let root = Nbt::Compound(vec![("DataVersion".into(), Nbt::Int(DATA_VERSION)), ("data".into(), settings)]);
    write_dat(&folder.join("world_gen_settings.dat"), &root)
}

fn write_dat(path: &Path, v: &Nbt) -> Result<(), Error> {
    crate::save::replace(path, &nbtio::gzip(&nbtio::encode_root(v)), false).map_err(|e| Error::io(path, e))
}

/// New `level.dat`; debug world: normal locked and spectator, whatever the choices
/// (hardcore included), like the game at initialisation.
fn level_dat(w: &NewWorld, spawn: [i32; 3], debug: bool) -> Nbt {
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64);
    let difficulty = if debug {
        "normal"
    } else if w.hardcore {
        "hard"
    } else {
        w.difficulty.as_str()
    };
    let game_type = if debug {
        3
    } else if w.hardcore {
        0
    } else {
        w.game_mode
    };
    let data = vec![
        (
            "difficulty_settings".into(),
            Nbt::Compound(vec![
                ("difficulty".into(), s(difficulty)),
                ("hardcore".into(), Nbt::Byte(i8::from(w.hardcore))),
                ("locked".into(), Nbt::Byte(i8::from(debug))),
            ]),
        ),
        ("Time".into(), Nbt::Long(0)),
        ("version_history".into(), Nbt::List(vec![Nbt::Int(DATA_VERSION)])),
        ("GameType".into(), Nbt::Int(game_type)),
        ("ServerBrands".into(), Nbt::List(vec![s("vanilla")])),
        ("version".into(), Nbt::Int(crate::level::STORAGE)),
        ("LastPlayed".into(), Nbt::Long(now)),
        (
            "spawn".into(),
            Nbt::Compound(vec![
                ("pos".into(), Nbt::IntArray(spawn.to_vec())),
                ("pitch".into(), Nbt::Float(0.0)),
                ("dimension".into(), s("minecraft:overworld")),
                ("yaw".into(), Nbt::Float(0.0)),
            ]),
        ),
        (
            "Version".into(),
            Nbt::Compound(vec![
                ("Snapshot".into(), Nbt::Byte(0)),
                ("Series".into(), s("main")),
                ("Id".into(), Nbt::Int(DATA_VERSION)),
                ("Name".into(), s(rc_data::game::VERSION)),
            ]),
        ),
        ("LevelName".into(), s(&w.name)),
        ("initialized".into(), Nbt::Byte(1)),
        ("WasModded".into(), Nbt::Byte(0)),
        ("DataVersion".into(), Nbt::Int(DATA_VERSION)),
        ("allowCommands".into(), Nbt::Byte(i8::from(w.allow_commands))),
        (
            "DataPacks".into(),
            Nbt::Compound(vec![
                ("Enabled".into(), Nbt::List(vec![s("vanilla")])),
                (
                    "Disabled".into(),
                    Nbt::List(vec![s("minecart_improvements"), s("redstone_experiments"), s("trade_rebalance")]),
                ),
            ]),
        ),
    ];
    Nbt::Compound(vec![("Data".into(), Nbt::Compound(data))])
}

/// Spawn point (spiral of chunks around the noise origin); the chunks generated
/// for the search are written into the regions.
fn find_spawn(
    dir: &Path,
    data: &Arc<VersionData>,
    regs: &crate::registries::Registries,
    settings: &crate::dims::GenSettings,
    height: crate::chunk::Height,
    bonus_chest: bool,
) -> Result<[i32; 3], Error> {
    let dimension = "minecraft:overworld";
    let (tx, rx) = crossbeam_channel::unbounded();
    let biomes = regs.entries("minecraft:worldgen/biome").to_vec();
    let setup = crate::generation::setup_for(data, dir, settings, dimension, height, biomes)
        .ok_or_else(|| Error::Format("generation settings unreadable".into()))?;
    let (kept_spec, seed) = (setup.spec.clone(), setup.seed);
    let mut w = Worker::new(setup, tx).map_err(Error::Refused)?;
    let origin = w.dim_gen().spawn_chunk();
    let fallback_y = w.dim_gen().spawn_height();
    let mut found = None;
    let (mut x, mut z, mut dx, mut dz) = (0i32, 0i32, 0i32, -1i32);
    for _ in 0..121 {
        if (-5..=5).contains(&x) && (-5..=5).contains(&z) {
            let p = (origin.0 + x, origin.1 + z);
            w.process(&[p]);
            if let Some(c) = w.chunk(p)
                && let Some(pos) = spawn_in_chunk(c, &w.dim_gen().blocks)
            {
                found = Some(pos);
                break;
            }
        }
        if x == z || (x < 0 && x == -z) || (x > 0 && x == 1 - z) {
            let old = dx;
            dx = -dz;
            dz = old;
        }
        x += dx;
        z += dz;
    }
    // Writing of the chunks produced (full and proto-chunks, in order of arrival).
    let region_dir = crate::world::dimension_dir(dir, dimension).join("region");
    std::fs::create_dir_all(&region_dir).map_err(|e| Error::io(&region_dir, e))?;
    let mut files: hashbrown::HashMap<String, RegionFile> = hashbrown::HashMap::new();
    // Full chunks kept until the end (light redone when a neighbour arrives), then written.
    let mut fulls: Vec<crate::chunk::Chunk> = Vec::new();
    let mut sink = Sink { rx, ents: Vec::new(), out: Vec::new() };
    sink.absorb(&mut fulls)?;
    let spawn = found.unwrap_or([origin.0 * 16 + 8, fallback_y, origin.1 * 16 + 8]);
    if bonus_chest {
        bonus_chest_at(&mut fulls, spawn, data, regs, &mut w, &mut sink, height)?;
    }
    // Proto-chunks still in memory (lazy writing): returned before writing; never
    // a full one (those follow and would replace their proto anyway).
    w.flush();
    sink.absorb(&mut fulls)?;
    let states = w.states();
    let mut encoder = nbtio::RootEncoder::default();
    for c in fulls {
        if let Some(n) = c.encode(data, states, height, 0) {
            sink.out.push(((c.x, c.z), encoder.encode(&n)));
        }
    }
    write_entities(dir, dimension, &sink.ents)?;
    for (p, bytes) in sink.out {
        let name = region_name(p.0, p.1);
        let f = match files.entry(name.clone()) {
            hashbrown::hash_map::Entry::Occupied(e) => e.into_mut(),
            hashbrown::hash_map::Entry::Vacant(e) => {
                let path = region_dir.join(&name);
                e.insert(RegionFile::open_or_create(&path).map_err(|er| Error::io(&path, er))?)
            }
        };
        f.write(local_index(p.0, p.1), p.0, p.1, &bytes).map_err(|e| Error::io(&region_dir, e))?;
    }
    for (_, f) in files {
        f.close().map_err(|e| Error::io(&region_dir, e))?;
    }
    if crate::generation::command_generators::keep_new_world_data() {
        let (wd, built) = w.into_generator();
        let reuse = crate::generation::command_generators::reuse_spawn_generator();
        keep_new_world(dir, kept_spec, seed, wd, reuse.then_some(built));
    }
    Ok(spawn)
}

/// Bonus chest at the spawn point (`chunk::place_bonus_chest`, non-reproducible world random),
/// then light redone of the full chunks touched and their neighbours.
fn bonus_chest_at(
    fulls: &mut Vec<crate::chunk::Chunk>,
    spawn: [i32; 3],
    data: &VersionData,
    regs: &crate::registries::Registries,
    w: &mut Worker,
    sink: &mut Sink,
    height: crate::chunk::Height,
) -> Result<(), Error> {
    let tags: hashbrown::HashMap<String, Vec<u32>> = regs
        .tags
        .iter()
        .find(|(r, _)| r == "minecraft:block")
        .map(|(_, t)| {
            t.iter()
                .map(|(n, ids)| {
                    let mut v: Vec<u32> = ids.iter().map(|&i| i as u32).collect();
                    v.sort_unstable();
                    (n.clone(), v)
                })
                .collect()
        })
        .unwrap_or_default();
    let rules = crate::chunk::heightmap_rules(data, &tags);
    let rng = crate::rng::Rng::from_time();
    // A torch on an edge column falls into the neighbouring chunk: the game generates it up to the
    // full status to place it, we do the same then start again with the same seed.
    let mut unavailable: Vec<(i32, i32)> = Vec::new();
    let touched = loop {
        let mut attempt = rng;
        match crate::chunk::place_bonus_chest(
            fulls,
            spawn,
            data,
            w.states(),
            (&rules, &unavailable),
            height,
            &mut attempt,
        ) {
            Ok(t) => break t,
            Err(q) => {
                w.process(&[q]);
                sink.absorb(fulls)?;
                if !fulls.iter().any(|c| (c.x, c.z) == q) {
                    unavailable.push(q);
                }
            }
        }
    };
    let mut relight: Vec<(i32, i32)> = Vec::new();
    for &(x, z) in &touched {
        for i in 0..9 {
            let q = (x + i % 3 - 1, z + i / 3 - 1);
            if !relight.contains(&q) && fulls.iter().any(|c| (c.x, c.z) == q) {
                relight.push(q);
            }
        }
    }
    let lt = rc_light::LightTables::new(data);
    type Layers = (Vec<rc_world::LightLayer>, Vec<rc_world::LightLayer>);
    let h = height.sections as i32 * 16;
    let lit: Vec<((i32, i32), Layers)> = if newworld_light() {
        // Columns of the full chunks unfolded once per position, those of the generator borrowed;
        // lighting in parallel (order of `relight` kept by the collection).
        use rayon::prelude::*;
        let mut need: Vec<(i32, i32)> = Vec::new();
        for &(x, z) in &relight {
            for i in 0..9 {
                let q = (x + i % 3 - 1, z + i / 3 - 1);
                if !need.contains(&q) {
                    need.push(q);
                }
            }
        }
        let unpacked: hashbrown::HashMap<(i32, i32), Vec<u32>> = need
            .par_iter()
            .filter_map(|&q| fulls.iter().find(|c| (c.x, c.z) == q).map(|c| (q, c.unpack_blocks())))
            .collect();
        let cols: hashbrown::HashMap<(i32, i32), &[u32]> = need
            .iter()
            .filter_map(|&q| match unpacked.get(&q) {
                Some(v) => Some((q, &v[..])),
                None => w.chunk(q).map(|d| (q, &d.blocks[..])),
            })
            .collect();
        // No scans.
        let column = |x: i32, z: i32| cols.get(&(x, z)).copied();
        let no_scan = |_: i32, _: i32| None::<&rc_light::ColumnScan>;
        relight.iter().copied().zip(rc_light::light_chunks(&lt, &relight, column, no_scan, h, true)).collect()
    } else {
        let blocks_of = |q: (i32, i32)| -> Option<Vec<u32>> {
            match fulls.iter().find(|c| (c.x, c.z) == q) {
                Some(c) => Some(c.unpack_blocks()),
                None => w.chunk(q).map(|d| d.blocks.clone()),
            }
        };
        relight
            .iter()
            .map(|&(x, z)| {
                let cols: Vec<Option<Vec<u32>>> = (0..9).map(|i| blocks_of((x + i % 3 - 1, z + i / 3 - 1))).collect();
                let refs: rc_light::Columns = std::array::from_fn(|i| cols[i].as_deref());
                ((x, z), rc_light::light_chunk(&lt, refs, h, true))
            })
            .collect()
    };
    for (q, (sky, block)) in lit {
        if let Some(c) = fulls.iter_mut().find(|c| (c.x, c.z) == q) {
            c.sky = sky;
            c.block = block;
        }
    }
    Ok(())
}

/// `RUSTCRAFT_OPT_NEWWORLDLIGHT` (default: on; `0`: columns cloned per lighting, one thread):
/// relight of the bonus chest on borrowed columns, in parallel.
fn newworld_light() -> bool {
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::generation::opt_switch(&C, "RUSTCRAFT_OPT_NEWWORLDLIGHT", true)
}

/// Structure entities of the full chunks produced: (chunk, entities).
type Produced = ((i32, i32), Vec<rc_proto::nbt::Nbt>);

/// What the generator returned during the spawn search.
struct Sink {
    rx: Receiver<Out>,
    /// Structure entities of the full chunks.
    ents: Vec<Produced>,
    /// Proto-chunks (and full ones, at the end) encoded, to write into their region.
    out: Vec<((i32, i32), Vec<u8>)>,
}

impl Sink {
    /// Stores the chunks that arrived: full ones (with their entities), light redone, proto-chunks.
    fn absorb(&mut self, fulls: &mut Vec<crate::chunk::Chunk>) -> Result<(), Error> {
        for o in self.rx.try_iter() {
            match o {
                Out::Full(c, e) => {
                    if !e.is_empty() {
                        self.ents.push(((c.x, c.z), e));
                    }
                    fulls.push(*c);
                }
                Out::Relight(p, sky, block) => {
                    if let Some(c) = fulls.iter_mut().find(|c| (c.x, c.z) == p) {
                        c.sky = sky;
                        c.block = block;
                    }
                }
                Out::Proto(p, b) => self.out.push((p, b)),
                Out::PlacedPieces(p, pieces) => {
                    if let Some(c) = fulls.iter_mut().find(|c| (c.x, c.z) == p) {
                        crate::generation::write_placed_pieces(c, &pieces);
                    }
                }
                Out::Disabled(e) => return Err(Error::Refused(e)),
                Out::Batch(_)
                | Out::ChangesApplied(_)
                | Out::Refused(..)
                | Out::FailedRead(..)
                | Out::Populated(_)
                | Out::OldHeights(_) => {}
            }
        }
        Ok(())
    }
}

/// Structure entities of the full chunks: `entities/` files of the dimension.
pub(crate) fn write_entities(dir: &Path, dimension: &str, ents: &[((i32, i32), Vec<rc_proto::nbt::Nbt>)]) -> Result<(), Error> {
    use rc_proto::nbt::Nbt;
    if ents.is_empty() {
        return Ok(());
    }
    let edir = crate::world::dimension_dir(dir, dimension).join("entities");
    std::fs::create_dir_all(&edir).map_err(|e| Error::io(&edir, e))?;
    let mut files: hashbrown::HashMap<String, RegionFile> = hashbrown::HashMap::new();
    for ((x, z), list) in ents {
        let root = Nbt::Compound(vec![
            ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
            ("Position".into(), Nbt::IntArray(vec![*x, *z])),
            ("Entities".into(), Nbt::List(list.clone())),
        ]);
        let name = region_name(*x, *z);
        let f = match files.entry(name.clone()) {
            hashbrown::hash_map::Entry::Occupied(e) => e.into_mut(),
            hashbrown::hash_map::Entry::Vacant(e) => {
                let path = edir.join(&name);
                e.insert(RegionFile::open_or_create(&path).map_err(|er| Error::io(&path, er))?)
            }
        };
        f.write(local_index(*x, *z), *x, *z, &nbtio::encode_root(&root)).map_err(|e| Error::io(&edir, e))?;
    }
    for (_, f) in files {
        f.close().map_err(|e| Error::io(&edir, e))?;
    }
    Ok(())
}

/// First valid spawn block of a chunk (columns x then z), like the game.
fn spawn_in_chunk(c: &DecoChunk, b: &Blocks) -> Option<[i32; 3]> {
    let top_y = c.min_y + c.height;
    for x in 0..16 {
        for z in 0..16 {
            let col = (x + 16 * z) as usize;
            let top = i32::from(c.heights[Hm::MotionBlocking as usize][col]) - 1;
            if top < c.min_y {
                continue;
            }
            let surface = i32::from(c.heights[Hm::WorldSurface as usize][col]) - 1;
            if surface <= top && surface > i32::from(c.heights[Hm::OceanFloor as usize][col]) - 1 {
                continue;
            }
            for y in (c.min_y..=top + 1).rev() {
                let st = if y >= top_y { 0 } else { c.blocks[c.index(x, y, z)] };
                let f = b.facts(st);
                if f.fluid != 0 {
                    break;
                }
                if f.coll_faces & (1 << Dir::Up as u8) != 0 {
                    return Some([c.cx * 16 + x, y + 1, c.cz * 16 + z]);
                }
            }
        }
    }
    None
}
