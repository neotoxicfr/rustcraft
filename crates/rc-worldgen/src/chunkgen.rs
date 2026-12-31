//! Complete chain of a dimension for singleplayer (`generation-decoration.md` § 1): terrain → decoration
//! chunk (network states) → decoration of the 3×3 area. "Noise" generators (the game's terrain)
//! and "flat" (layers). Initial spawn point (noise search, § spawn).
//!
//! Everything is prepared once per world and dimension; the per-chunk calls are `&self` and
//! shareable between threads (parallelism is the caller's business).

use std::borrow::Borrow;
use std::path::Path;
use std::sync::Arc;

use crate::{Error, PackOverlay};
use crate::biome::{BiomeSource, ChunkBiomes, ClimateList, quantize};
use crate::blend::{Blend, OldChunk};
use crate::data::{DataPack, full_id};
use crate::decor::{DecorStats, Decorator};
use crate::decor_blocks::{Blocks, State};
use crate::decor_data::DecorData;
use crate::decor_region::{DecoChunk, FINAL_HMS, Hm, OldStep, Region};
use crate::json::Json;
use crate::palette::{AIR, BlockId};
use crate::proto::ProtoTerrain;
use crate::sampler::{Ctx, Sid};
use crate::structure::{References, Start, StructureGen, referenced_starts, referenced_starts_cloned};
use crate::structure_beard::Beard;
use crate::structure_place::ProcLists;
use crate::terrain::StructureDensity;
use crate::terrain::{BiomeCache, TerrainGenerator, world_height};

/// Game data useful to generation, read once from the jar (and the official reports).
pub struct WorldData {
    pub pack: Arc<DataPack>,
    pub decor: DecorData,
    pub blocks: Arc<Blocks>,
    /// Structure templates (read on demand).
    pub templates: Arc<crate::template::Templates>,
    /// The data packs these data were read under.
    pub packs: Arc<PackOverlay>,
    /// Biome parameter lists already parsed, per preset (`RUSTCRAFT_OPT_SHARED_CLIMATE_LISTS`).
    climate_lists: std::sync::Mutex<Vec<(String, ClimateList)>>,
    /// Processor lists shared by every generator of these data (`RUSTCRAFT_OPT_SHARED_PROC_LISTS`).
    proc_lists: std::sync::OnceLock<Arc<ProcLists>>,
}

impl std::fmt::Debug for WorldData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WorldData({} files, {:?})", self.pack.len(), self.blocks)
    }
}

impl WorldData {
    /// `jar`: client (or server) jar; `reports`: `reports/` folder of the official data
    /// generator (biome parameter lists), if it exists.
    pub fn load(jar: &Path, reports: Option<&Path>, v: &rc_data::VersionData) -> Result<Self, Error> {
        Self::load_with_packs(jar, reports, v, &Arc::default())
    }

    /// [`WorldData::load`] under the data packs of a world.
    pub fn load_with_packs(
        jar: &Path,
        reports: Option<&Path>,
        v: &rc_data::VersionData,
        packs: &Arc<PackOverlay>,
    ) -> Result<Self, Error> {
        let mut pack = DataPack::from_jar(jar)?;
        if let Some(r) = reports {
            pack.add_reports(r)?;
        }
        let mut decor = DecorData::from_jar(jar)?;
        if !packs.is_empty() {
            pack.apply(packs)?;
            decor.apply(packs);
        }
        let blocks = Arc::new(Blocks::new(v, &decor)?);
        let key = blocks_key(jar, v) + &packs.digest();
        let templates = Arc::new(crate::template::Templates::for_world(decor.files_of("template"), &blocks, key));
        Ok(WorldData {
            pack: Arc::new(pack),
            decor,
            blocks,
            templates,
            packs: packs.clone(),
            climate_lists: Default::default(),
            proc_lists: Default::default(),
        })
    }

    /// Biome parameter list of a preset (report of the data generator): parsed once per world
    /// data, then copied for each generator, which is far cheaper than parsing the report again.
    fn climate_list(&self, preset: &str) -> Result<ClimateList, Error> {
        // A data pack may name one of the game's two lists otherwise.
        let named = self.pack.json("multi_noise_biome_source_parameter_list", preset).ok();
        let preset = named.as_ref().and_then(|j| j.get("preset")).and_then(Json::as_str).unwrap_or(preset);
        if !crate::opt::shared_climate_lists() {
            return ClimateList::from_report(&self.pack, preset);
        }
        let mut lists = self.climate_lists.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, list)) = lists.iter().find(|(p, _)| p == preset) {
            return Ok(list.clone());
        }
        let list = ClimateList::from_report(&self.pack, preset)?;
        lists.push((preset.to_owned(), list.clone()));
        Ok(list)
    }

    /// Processor lists of the data, analysed on demand: one table shared by every decorator and
    /// structure generator of these data (old path: a new table for each).
    pub fn proc_lists(&self) -> Arc<ProcLists> {
        if !crate::opt::shared_proc_lists() {
            return Arc::new(ProcLists::new(&self.decor));
        }
        self.proc_lists.get_or_init(|| Arc::new(ProcLists::new(&self.decor))).clone()
    }

    /// Data shared by all the users of the same jar in the process (dimension generators,
    /// spawn point search, `/locate`, `/place`): built once as long as
    /// a user holds them (the cache only keeps a weak reference: nothing stays in
    /// memory once the world is closed). The data depend on the jar, the reports, the version and
    /// what the world's data packs change of them (`packs`).
    /// `RUSTCRAFT_OPT_WORLDDATA_SHARE=0`: each call reloads (old path).
    pub fn shared(
        jar: &Path,
        reports: Option<&Path>,
        v: &rc_data::VersionData,
        packs: &Arc<PackOverlay>,
    ) -> Result<Arc<Self>, Error> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| rc_data::env_str!("RUSTCRAFT_OPT_WORLDDATA_SHARE") != Some("0")) {
            return Self::load_with_packs(jar, reports, v, packs).map(Arc::new);
        }
        type Key = (std::path::PathBuf, Option<std::path::PathBuf>, String, usize, usize);
        static CACHE: std::sync::Mutex<Vec<(Key, std::sync::Weak<WorldData>)>> = std::sync::Mutex::new(Vec::new());
        let key: Key = (
            std::fs::canonicalize(jar).unwrap_or_else(|_| jar.to_path_buf()),
            reports.map(Path::to_path_buf),
            v.version.clone(),
            v.states.len(),
            v.blocks.len(),
        );
        // Lock held during loading: two threads that need it at the same time only make
        // one.
        let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.retain(|(_, w)| w.strong_count() > 0);
        let same = |(k, w): &(Key, std::sync::Weak<WorldData>)| {
            if *k == key { w.upgrade().filter(|wd| wd.packs == *packs) } else { None }
        };
        if let Some(wd) = c.iter().find_map(same) {
            return Ok(wd);
        }
        let wd = Arc::new(Self::load_with_packs(jar, reports, v, packs)?);
        c.push((key, Arc::downgrade(&wd)));
        Ok(wd)
    }
}

/// Names what the blocks of the generation data come from (jar and game version): the key of the
/// state tables the process keeps (`RUSTCRAFT_OPT_KEEP_TRANSFORMS`).
fn blocks_key(jar: &Path, v: &rc_data::VersionData) -> String {
    let jar = std::fs::canonicalize(jar).unwrap_or_else(|_| jar.to_path_buf());
    format!("{}|{}|{}|{}", jar.display(), v.version, v.states.len(), v.blocks.len())
}

/// Generator of a dimension as described by the world settings.
#[derive(Debug, Clone, PartialEq)]
pub enum GenSpec {
    /// Noise settings (`minecraft:overworld`…, or their JSON when the world writes them in place)
    /// and biome source.
    Noise {
        settings: String,
        source: SourceSpec,
    },
    Flat(FlatSpec),
    /// Demo world of all the states (not generated here: empty).
    Debug,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SourceSpec {
    /// Named parameter list (`minecraft:overworld`, `minecraft:nether`).
    MultiNoise(String),
    /// Parameter list written in place: its JSON.
    MultiNoiseList(Json),
    TheEnd,
    Fixed(String),
    /// Checkerboard: biomes (identifiers or `#tag`, in order) and scale.
    Checkerboard {
        biomes: Vec<String>,
        scale: i32,
    },
}

/// Flat world: layers from bottom to top (state, thickness), biome, decoration.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatSpec {
    pub layers: Vec<(String, i32)>,
    pub biome: String,
    pub features: bool,
    pub lakes: bool,
    /// Allowed structure sets (`structure_overrides`, identifiers or `#tag`);
    /// `None`: all those for which a biome is possible.
    pub structure_overrides: Option<Vec<String>>,
}

impl FlatSpec {
    /// Default flat settings of the game (fallback when the preset is not readable):
    /// bedrock, 2 dirt, grass, plains, strongholds and villages.
    pub fn classic() -> Self {
        FlatSpec {
            layers: vec![
                ("minecraft:bedrock".into(), 1),
                ("minecraft:dirt".into(), 2),
                ("minecraft:grass_block".into(), 1),
            ],
            biome: "minecraft:plains".into(),
            features: false,
            lakes: false,
            structure_overrides: Some(vec!["minecraft:strongholds".into(), "minecraft:villages".into()]),
        }
    }

    /// Refuses the layers the game refuses to read (a thickness outside 0..=4064, or a total
    /// above 4064: the span of heights a dimension can have), before any layer is expanded block
    /// by block: a thickness read from a world's settings can be anything.
    pub fn check_layers(&self) -> Result<(), Error> {
        let mut total = 0i64;
        for (name, n) in &self.layers {
            if !(0..=FLAT_LAYERS_MAX).contains(&i64::from(*n)) {
                return Err(Error::Format(format!("flat layer {name}: thickness {n} outside 0..={FLAT_LAYERS_MAX}")));
            }
            total += i64::from(*n);
        }
        if total > FLAT_LAYERS_MAX {
            return Err(Error::Format(format!("flat layers: total thickness {total} above {FLAT_LAYERS_MAX}")));
        }
        Ok(())
    }
}

/// Highest thickness of a flat world's layer, and of all its layers together.
const FLAT_LAYERS_MAX: i64 = 4064;

enum Kind {
    Noise(Box<TerrainGenerator>),
    /// `spec`: settings (structures); `t`: "generator" view of the structures, prepared by
    /// [`DimGen::enable_structures`].
    Flat {
        layers: Vec<State>,
        spec: Box<FlatSpec>,
        t: Option<Box<TerrainGenerator>>,
    },
    /// "Debug" world: empty terrain, then at decoration a barrier floor at y = 60 and
    /// all the block states in a grid (every other cell) at y = 70.
    Debug,
}

/// State of the "debug" world grid at (x, z): air outside the odd positive cells.
pub fn debug_state_at(x: i32, z: i32, state_count: usize, air: State) -> State {
    if x <= 0 || z <= 0 || x % 2 == 0 || z % 2 == 0 {
        return air;
    }
    let n = state_count as f32;
    let ceil = |v: f32| {
        let i = v as i32;
        if v > i as f32 { i + 1 } else { i }
    };
    let width = ceil(n.sqrt());
    let height = ceil(n / width as f32);
    let (gx, gz) = (x / 2, z / 2);
    if gx >= width || gz >= height {
        return air;
    }
    let index = (gx * width + gz).unsigned_abs() as usize;
    if index < state_count { index as State } else { air }
}

/// Spawn target point: (function, quantised (min, max)) per parameter.
type SpawnTarget = Vec<(Sid, (i64, i64))>;

/// Optimised paths of the conversion of a terrain proto-chunk into a decoration chunk. Default:
/// `RUSTCRAFT_OPT_*` switches read at startup; the equivalence tests set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversionOpts {
    /// `SKIP_AIR_SECTIONS`: a section of plain air is not converted cell by cell, and the highest
    /// other section bounds the walk of the final height maps.
    pub skip_air_sections: bool,
    /// `CONVERT_WITH_HEIGHTMAPS`: conversion layer by layer from the top, finding the four final
    /// height maps on the way.
    pub heightmaps_while_converting: bool,
    /// `REUSE_PROTO_BUFFER`: the proto-chunk's block buffer goes back to its thread for the next one.
    pub reuse_proto_buffer: bool,
}

impl ConversionOpts {
    pub const OLD: ConversionOpts =
        ConversionOpts { skip_air_sections: false, heightmaps_while_converting: false, reuse_proto_buffer: false };
    pub const NEW: ConversionOpts =
        ConversionOpts { skip_air_sections: true, heightmaps_while_converting: true, reuse_proto_buffer: true };

    pub fn from_env() -> Self {
        ConversionOpts {
            skip_air_sections: crate::opt::skip_air_sections(),
            heightmaps_while_converting: crate::opt::convert_with_heightmaps(),
            reuse_proto_buffer: crate::opt::reuse_proto_buffer(),
        }
    }
}

/// How the structure references of a chunk reach its terrain and its decoration. Default:
/// `RUSTCRAFT_OPT_*` switches read at startup; the equivalence tests set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceUse {
    /// `REFERENCES_ONCE`: one walk serves the beard and the saved compound of a new chunk.
    pub one_walk_for_terrain: bool,
    /// `REUSE_TERRAIN_REFERENCES`: the decoration uses the references of that walk again (only
    /// with `one_walk_for_terrain`, which hands them out).
    pub kept_for_decoration: bool,
    /// `REFERENCED_WITHOUT_CLONE`: the referenced starts are borrowed, not copied.
    pub borrowed_starts: bool,
}

impl ReferenceUse {
    pub const OLD: ReferenceUse =
        ReferenceUse { one_walk_for_terrain: false, kept_for_decoration: false, borrowed_starts: false };
    pub const NEW: ReferenceUse =
        ReferenceUse { one_walk_for_terrain: true, kept_for_decoration: true, borrowed_starts: true };

    pub fn from_env() -> Self {
        ReferenceUse {
            one_walk_for_terrain: crate::opt::references_once(),
            kept_for_decoration: crate::opt::reuse_terrain_references(),
            borrowed_starts: crate::opt::referenced_without_clone(),
        }
    }
}

/// References of a chunk walked for its terrain ([`DimGen::terrain_with_structures`]), which its
/// owner keeps until the chunk is decorated ([`DimGen::decorate_reusing`]).
#[derive(Debug)]
pub struct TerrainReferences {
    chunk: (i32, i32),
    references: References,
    /// Clears of the start cache counted before the walk.
    start_cache_clears: usize,
}

impl TerrainReferences {
    /// The start lists held are still the ones the start cache hands out for the chunk `center`.
    /// After a clear the cache builds new start objects, and the pieces placed must be the cache's:
    /// a scattered piece (pyramid, temple, hut) records its state in them. Without "first inserted
    /// wins", a list can also be replaced in the cache with no clear to tell.
    fn still_current(&self, sg: &StructureGen, center: (i32, i32)) -> bool {
        crate::structure::starts_or_insert() && self.chunk == center && self.start_cache_clears == sg.starts_clears()
    }

    /// The references kept, for the tests.
    #[doc(hidden)]
    pub fn references_mut(&mut self) -> &mut References {
        &mut self.references
    }
}

/// What the conversion of the blocks leaves to do for the final height maps.
enum FinalMapsToDo {
    /// Found during the conversion.
    Nothing,
    /// Every cell from this y up is plain air.
    WalkBelow(i32),
    /// The whole chunk to walk.
    WalkAll,
}

/// Ready generator of a dimension.
pub struct DimGen {
    kind: Kind,
    pub deco: Option<Arc<Decorator>>,
    pub blocks: Arc<Blocks>,
    /// Terrain block identifier → network state.
    to_state: Vec<State>,
    /// Terrain block identifier → height map bits of its network state.
    final_map_bits: Vec<u8>,
    /// Optimised paths of the conversion into decoration chunks.
    pub conversion: ConversionOpts,
    /// Paths of the structure references through terrain and decoration.
    pub reference_use: ReferenceUse,
    pub dimension: String,
    pub seed: i64,
    pub min_y: i32,
    pub height: i32,
    pub sea_level: i32,
    gen_min_y: i32,
    gen_depth: i32,
    /// Names of the biomes, indexed by the chunk values.
    pub biome_names: Vec<String>,
    spawn_targets: Vec<SpawnTarget>,
    /// Structures (world with structures, noise generator).
    pub structures: Option<Arc<crate::structure::StructureGen>>,
    /// What it takes to build the two generators below (noise world): data, settings, biome source.
    old_terrain_parts: Option<Box<(Arc<DataPack>, String, BiomeSource)>>,
    /// Regeneration generator below y = 0 (and its state table), built at the first converted chunk.
    retro_gen: std::sync::OnceLock<Option<RetroGen>>,
    /// Generator of the chunks that blend into old terrain, built at the first of them.
    blending_gen: std::sync::OnceLock<Option<Box<TerrainGenerator>>>,
}

/// An old chunk as the generation around it sees it.
#[derive(Debug, Clone)]
pub struct OldNeighbour {
    /// What the new terrain blends into; `None`: the old terrain was not kept, only the biomes were.
    pub edges: Option<Arc<OldChunk>>,
    /// Biomes of its whole column ([`DecoChunk::biomes`]).
    pub biomes: Vec<u16>,
    /// Its part below 0 is still to be made (its biomes too).
    pub without_band: bool,
}

/// Gives the old chunk at a position, `None` for a chunk of this version.
pub type OldAround<'a> = dyn Fn((i32, i32)) -> Option<Arc<OldNeighbour>> + Sync + 'a;

/// What a chunk near old ones is made from: the old chunks, and the biomes of the 3 × 3 chunks as
/// they really are ([`DimGen::prepare_biomes_near_old`]).
#[derive(Clone, Copy)]
pub struct OldSurroundings<'a> {
    pub old: &'a OldAround<'a>,
    pub biomes: &'a BiomeCache,
}

impl OldSurroundings<'_> {
    /// What the chunk `at` blends into, `None` out of reach of every old chunk.
    fn blend(&self, at: (i32, i32)) -> Option<Arc<Blend>> {
        Blend::around(at, |p| (self.old)(p)?.edges.clone()).map(Arc::new)
    }
}

impl std::fmt::Debug for OldSurroundings<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OldSurroundings({} chunks with biomes)", self.biomes.chunks.len())
    }
}

type RetroGen = (Box<TerrainGenerator>, Vec<State>);

/// Cave biomes kept by the regeneration below y = 0 (tag `generated_in_below_zero_retrogen`); the other
/// quarts take the old biome of the column at y = 0.
const RETAINED_RETRO_BIOMES: [&str; 5] = [
    "minecraft:lush_caves",
    "minecraft:dripstone_caves",
    "minecraft:deep_dark",
    "minecraft:sulfur_caves",
    "minecraft:ice_caves",
];

impl std::fmt::Debug for DimGen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DimGen({}, seed {}, {} biomes)", self.dimension, self.seed, self.biome_names.len())
    }
}

/// Distance of a quantised value to a climate parameter interval.
fn param_distance((min, max): (i64, i64), v: i64) -> i64 {
    let above = v - max;
    if above > 0 { above } else { (min - v).max(0) }
}

/// Points visited by one spiral of the spawn search around `origin`: rings of `step` blocks up
/// to `max_r`, the angle advancing by `step / radius` (single precision, like the game).
fn spawn_spiral(origin: (i32, i32), max_r: f32, step: f32) -> Vec<(i32, i32)> {
    let mut points = Vec::new();
    let mut angle = 0.0f32;
    let mut radius = step;
    while radius <= max_r {
        let x = origin.0 + (crate::jmath::sin(f64::from(angle)) * f64::from(radius)) as i32;
        let z = origin.1 + (crate::jmath::cos(f64::from(angle)) * f64::from(radius)) as i32;
        points.push((x, z));
        angle += step / radius;
        if f64::from(angle) > std::f64::consts::PI * 2.0 {
            angle = 0.0;
            radius += step;
        }
    }
    points
}

fn parse_param(j: &Json) -> Option<(i64, i64)> {
    match j {
        Json::Arr(a) if a.len() == 2 => Some((quantize(a[0].as_f32()?), quantize(a[1].as_f32()?))),
        Json::Num(_) => {
            let q = quantize(j.as_f32()?);
            Some((q, q))
        }
        _ => None,
    }
}

impl DimGen {
    /// Generator of one of the game's dimensions (`minecraft:overworld`…), at its usual height.
    pub fn new(w: &WorldData, spec: &GenSpec, dimension: &str, seed: i64) -> Result<Self, Error> {
        Self::with_height(w, spec, dimension, world_height(dimension), seed)
    }

    /// Generator of a dimension whose world has the given bottom and height (`min_y`, `height`):
    /// its dimension type decides them, not its name nor its noise settings.
    pub fn with_height(
        w: &WorldData,
        spec: &GenSpec,
        dimension: &str,
        (min_y, height): (i32, i32),
        seed: i64,
    ) -> Result<Self, Error> {
        let dimension = full_id(dimension);
        match spec {
            GenSpec::Noise { settings, source } => {
                let (pack, settings) = if settings.starts_with('{') {
                    let mut pack = DataPack::clone(&w.pack);
                    pack.insert("noise_settings/minecraft:written_in_place", settings.clone());
                    (Arc::new(pack), "minecraft:written_in_place")
                } else {
                    (w.pack.clone(), settings.as_str())
                };
                let src = match source {
                    SourceSpec::MultiNoise(p) => BiomeSource::MultiNoise(w.climate_list(p)?),
                    SourceSpec::MultiNoiseList(j) => BiomeSource::MultiNoise(ClimateList::from_json(j, false)?),
                    SourceSpec::TheEnd => BiomeSource::TheEnd,
                    SourceSpec::Fixed(b) => BiomeSource::Fixed(full_id(b)),
                    SourceSpec::Checkerboard { biomes, scale } => {
                        BiomeSource::checkerboard(&crate::biome::biome_list(&w.decor, biomes), *scale)?
                    }
                };
                let old_terrain_parts = Some(Box::new((pack.clone(), full_id(settings), src.clone())));
                let mut t = TerrainGenerator::new(&pack, &full_id(settings), src, seed, min_y, height)?;
                let to_state = (0..t.blocks.len())
                    .map(|i| {
                        let name = t.blocks.name(i as u16);
                        w.blocks.state_from_str(name).ok_or_else(|| Error::Missing(format!("state {name}")))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let final_map_bits = to_state.iter().map(|&s| w.blocks.facts(s).hm).collect();
                let spawn_targets = Self::spawn_targets(&pack, settings, &mut t)?;
                let biome_names = t.biome_names.clone();
                let mut deco = Decorator::new(&w.decor, &w.blocks, &biome_names, seed)?;
                deco.templates = Some(w.templates.clone());
                deco.procs = Some(w.proc_lists());
                let s = &t.g.settings;
                let (sea_level, gen_min_y, gen_depth) = (s.sea_level, s.min_y, s.height);
                Ok(DimGen {
                    kind: Kind::Noise(Box::new(t)),
                    deco: Some(Arc::new(deco)),
                    blocks: w.blocks.clone(),
                    to_state,
                    final_map_bits,
                    conversion: ConversionOpts::from_env(),
                    reference_use: ReferenceUse::from_env(),
                    dimension,
                    seed,
                    min_y,
                    height,
                    sea_level,
                    gen_min_y,
                    gen_depth,
                    biome_names,
                    spawn_targets,
                    structures: None,
                    old_terrain_parts,
                    retro_gen: std::sync::OnceLock::new(),
                    blending_gen: std::sync::OnceLock::new(),
                })
            }
            GenSpec::Flat(f) => {
                // Checked once here: `enable_structures` expands the same settings again.
                f.check_layers()?;
                let mut layers = Vec::new();
                for (name, n) in &f.layers {
                    let s = crate::data::with_full_id(name, |n| w.blocks.state_from_str(n))
                        .ok_or_else(|| Error::Missing(format!("state {name}")))?;
                    for _ in 0..*n {
                        layers.push(s);
                    }
                }
                // The game removes from the filling the layers that do not block movement and
                // places them as the last decoration step (where air remains).
                let air = w.blocks.default_state(w.blocks.k.air);
                let void_gen = layers.iter().all(|&s| w.blocks.is(s, w.blocks.k.air));
                let mut fill = Vec::new();
                for (i, s) in layers.iter_mut().enumerate() {
                    if w.blocks.facts(*s).hm & Hm::MotionBlocking.bit() == 0 {
                        fill.push((i as i32, *s));
                        *s = air;
                    }
                }
                layers.truncate(height as usize);
                let biome_names = vec![full_id(&f.biome)];
                let adj = crate::decor::FlatAdjust {
                    biome: f.biome.clone(),
                    lakes: f.lakes,
                    decoration: f.features,
                    void_gen,
                    fill,
                };
                let deco = Some(Arc::new(Decorator::new_flat(&w.decor, &w.blocks, &adj, seed)?));
                Ok(DimGen {
                    kind: Kind::Flat { layers, spec: Box::new(f.clone()), t: None },
                    deco,
                    blocks: w.blocks.clone(),
                    to_state: Vec::new(),
                    final_map_bits: Vec::new(),
                    conversion: ConversionOpts::from_env(),
                    reference_use: ReferenceUse::from_env(),
                    dimension,
                    seed,
                    min_y,
                    height,
                    sea_level: -63,
                    gen_min_y: 0,
                    gen_depth: 384,
                    biome_names,
                    spawn_targets: Vec::new(),
                    structures: None,
                    old_terrain_parts: None,
                    retro_gen: std::sync::OnceLock::new(),
                    blending_gen: std::sync::OnceLock::new(),
                })
            }
            GenSpec::Debug => Ok(DimGen {
                kind: Kind::Debug,
                deco: None,
                blocks: w.blocks.clone(),
                to_state: Vec::new(),
                final_map_bits: Vec::new(),
                conversion: ConversionOpts::from_env(),
                reference_use: ReferenceUse::from_env(),
                dimension,
                seed,
                min_y,
                height,
                sea_level: 63,
                gen_min_y: min_y,
                gen_depth: height,
                biome_names: vec!["minecraft:plains".into()],
                spawn_targets: Vec::new(),
                structures: None,
                old_terrain_parts: None,
                retro_gen: std::sync::OnceLock::new(),
                blending_gen: std::sync::OnceLock::new(),
            }),
        }
    }

    fn spawn_targets(pack: &DataPack, settings: &str, t: &mut TerrainGenerator) -> Result<Vec<SpawnTarget>, Error> {
        let targets = if crate::opt::noise_settings_read_once() {
            t.g.settings.spawn_target.clone()
        } else {
            pack.json("noise_settings", settings)?.get("spawn_target").cloned()
        };
        let mut out = Vec::new();
        for point in targets.as_ref().and_then(Json::as_array).unwrap_or(&[]) {
            let Json::Obj(m) = point else { continue };
            let mut v = Vec::new();
            for (id, p) in m {
                let sid = t.g.compile_named(id)?;
                let range = parse_param(p).ok_or_else(|| Error::Format(format!("spawn_target {id}")))?;
                v.push((sid, range));
            }
            out.push(v);
        }
        Ok(out)
    }

    /// Enables the structures (world setting `generate_structures`); no effect outside noise.
    pub fn enable_structures(&mut self, w: &WorldData) -> Result<(), Error> {
        let flat = match &mut self.kind {
            Kind::Noise(_) => None,
            Kind::Flat { spec, t, .. } => {
                // "Generator" view of the flat world (heights, columns, single biome) and
                // decorator reduced to structures if the world has no decoration.
                // Non-blocking layers seen as air (removed from the filling).
                let names: Vec<String> = spec
                    .layers
                    .iter()
                    .flat_map(|(n, k)| {
                        let blocking = crate::data::with_full_id(n, |f| w.blocks.state_from_str(f))
                            .is_some_and(|s| w.blocks.facts(s).hm & Hm::MotionBlocking.bit() != 0);
                        let n = if blocking { full_id(n) } else { "minecraft:air".to_owned() };
                        std::iter::repeat_n(n, (*k).max(0) as usize)
                    })
                    .collect();
                *t = Some(Box::new(TerrainGenerator::flat(
                    &w.pack,
                    &names,
                    &spec.biome,
                    self.seed,
                    self.min_y,
                    self.height,
                )?));
                if let Some(d) = self.deco.as_mut().and_then(Arc::get_mut) {
                    d.templates = Some(w.templates.clone());
                    d.procs = Some(w.proc_lists());
                }
                Some(spec.structure_overrides.clone())
            }
            Kind::Debug => return Ok(()),
        };
        let mut sg = crate::structure::StructureGen::new(
            &w.decor,
            &w.blocks,
            w.templates.clone(),
            w.proc_lists(),
            &self.biome_names,
            self.seed,
            flat.is_some(),
        )?;
        if let Some(overrides) = flat {
            sg.keep_flat_sets(&w.decor, overrides.as_deref());
        }
        sg.deco = self.deco.clone();
        // Spawn search on the noise done only if a set is placed at the origin
        // (none in the game data: data packs only).
        if sg.sets.iter().any(|s| matches!(s.placement, crate::structure::Placement::Origin)) {
            sg.origin = self.spawn_chunk();
        }
        self.structures = Some(Arc::new(sg));
        Ok(())
    }

    /// Computes all the stronghold ring positions now (to call outside the pool).
    pub fn warm_rings(&self) {
        if let (Some(sg), Some(t)) = (&self.structures, self.structure_terrain()) {
            sg.warm_rings(t);
        }
    }

    /// Generator seen by the structures (noise, or flat world view).
    pub fn structure_terrain(&self) -> Option<&TerrainGenerator> {
        match &self.kind {
            Kind::Noise(t) => Some(t),
            Kind::Flat { t, .. } => t.as_deref(),
            Kind::Debug => None,
        }
    }

    /// Start of the structure `id` at chunk (cx, cz), placement rules and biome ignored
    /// (`place structure`); `None` without structures or if it cannot start there.
    pub fn structure_start_anywhere(&self, id: &str, cx: i32, cz: i32) -> Option<crate::structure::Start> {
        let (sg, t) = (self.structures.as_ref()?, self.structure_terrain()?);
        sg.start_anywhere(id, cx, cz, t, &self.blocks)
    }

    /// Jigsaw assembly from a pool at a position (jigsaw block, `place jigsaw`).
    pub fn jigsaw_start(&self, pool: &str, target: &str, depth: i32, pos: [i32; 3]) -> Option<crate::structure::Start> {
        let (sg, t) = (self.structures.as_ref()?, self.structure_terrain()?);
        sg.jigsaw_at(pool, target, depth, pos, t, &self.blocks)
    }

    /// Structure starts of a chunk (empty without structures).
    pub fn structure_starts(&self, cx: i32, cz: i32) -> Arc<Vec<crate::structure::Start>> {
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => sg.starts(cx, cz, t, &self.blocks),
            _ => Arc::new(Vec::new()),
        }
    }

    /// Disk-composed `structures` of a chunk (empty without structures).
    pub fn structures_nbt(&self, cx: i32, cz: i32) -> rc_proto::nbt::Nbt {
        use rc_proto::nbt::Nbt;
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => crate::structure_nbt::chunk_structures(sg, cx, cz, t, &self.blocks),
            _ => Nbt::Compound(vec![
                ("References".into(), Nbt::Compound(Vec::new())),
                ("starts".into(), Nbt::Compound(Vec::new())),
            ]),
        }
    }

    /// The `starts` of [`Self::structures_nbt`] alone, as their pieces are now (empty without
    /// structures).
    pub fn starts_nbt(&self, cx: i32, cz: i32) -> rc_proto::nbt::Nbt {
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => crate::structure_nbt::chunk_starts(sg, cx, cz, t, &self.blocks, None),
            _ => rc_proto::nbt::Nbt::Compound(Vec::new()),
        }
    }

    /// Writes into the chunk's `structures` compound the current state of its starts' pieces that
    /// placement changed (kept height, chest or spawner placed), as the game saves its live start.
    /// Called after a decoration for the region, for the starting chunk of a spider corridor placed
    /// farther, and before the chunk leaves as a full chunk: a stronghold corridor far from the
    /// starting chunk is placed outside its region. Not when a proto-chunk is written: that moment
    /// depends on evictions, and the file would with it. Returns whether anything changed.
    pub fn refresh_placement_state(&self, c: &mut DecoChunk) -> bool {
        let (cx, cz) = (c.cx, c.cz);
        c.structures.as_mut().is_some_and(|s| self.refresh_structures(cx, cz, s))
    }

    /// [`Self::refresh_placement_state`] on the `structures` compound of chunk (cx, cz) alone.
    pub fn refresh_structures(&self, cx: i32, cz: i32, structures: &mut rc_proto::nbt::Nbt) -> bool {
        let (Some(sg), Some(t)) = (&self.structures, self.structure_terrain()) else { return false };
        crate::structure_nbt::refresh_placement_state(sg, cx, cz, t, &self.blocks, structures)
    }

    /// Takes back the placement state recorded in the `structures` compound of chunk (cx, cz)
    /// (`structure_nbt::restore_placement_state`).
    pub fn restore_structures(&self, cx: i32, cz: i32, structures: &rc_proto::nbt::Nbt) {
        if let (Some(sg), Some(t)) = (&self.structures, self.structure_terrain()) {
            crate::structure_nbt::restore_placement_state(sg, cx, cz, t, &self.blocks, structures);
        }
    }

    /// A spider corridor born in chunk `start` crosses chunk `over`, its spawner placed or not
    /// (`structure_nbt::spider_corridor_over`); false without structures.
    pub fn spider_corridor_over(&self, start: (i32, i32), over: (i32, i32), placed: bool) -> bool {
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => crate::structure_nbt::spider_corridor_over(sg, start, over, placed, t, &self.blocks),
            _ => false,
        }
    }

    /// Pieces of the starts born in chunk (cx, cz) that placement changed, for a starting chunk
    /// already out of the generator (`structure_nbt::placed_pieces`); empty without structures.
    pub fn placed_pieces(&self, cx: i32, cz: i32) -> Vec<crate::structure_nbt::PlacedPiece> {
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => crate::structure_nbt::placed_pieces(sg, cx, cz, t, &self.blocks),
            _ => Vec::new(),
        }
    }

    /// Like `structures_nbt` for a converted chunk (`retrogen`): the starts
    /// whose box leaves the −64..−1 band are rejected.
    pub fn structures_nbt_retro(&self, cx: i32, cz: i32) -> rc_proto::nbt::Nbt {
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => crate::structure_nbt::chunk_structures_in(
                sg,
                cx,
                cz,
                t,
                &self.blocks,
                Some(crate::decor_region::RETRO_BAND),
            ),
            _ => self.structures_nbt(cx, cz),
        }
    }

    /// Terrain generator (noise worlds).
    pub fn terrain_generator(&self) -> Option<&TerrainGenerator> {
        match &self.kind {
            Kind::Noise(t) => Some(t),
            _ => None,
        }
    }

    /// Prepares the biomes of several chunks (in parallel) before their terrain.
    pub fn prepare_biomes(&self, cache: &mut BiomeCache, targets: &[(i32, i32)]) {
        if let Kind::Noise(t) = &self.kind {
            t.prepare_biomes(cache, targets);
        }
    }

    /// Chunk at status `terrain` (blocks, biomes, primed generation and final height maps,
    /// post-processing marks).
    pub fn terrain(
        &self,
        cx: i32,
        cz: i32,
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
    ) -> DecoChunk {
        let flat_layers = match &self.kind {
            Kind::Noise(t) => return self.noise_terrain(t, cx, cz, cache, structures),
            Kind::Flat { layers, .. } => Some(layers),
            Kind::Debug => None,
        };
        let mut c = DecoChunk::new(cx, cz, self.min_y, self.height);
        c.blocks.fill(self.blocks.default_state(self.blocks.k.air));
        if let Some(layers) = flat_layers {
            for (i, &s) in layers.iter().enumerate() {
                let base = i * 256;
                c.blocks[base..base + 256].fill(s);
            }
            c.prime_maps(&self.blocks, &[Hm::WorldSurfaceWg, Hm::OceanFloorWg]);
        }
        c.prime_final_heightmaps(&self.blocks);
        c
    }

    /// [`Self::terrain`] of the noise generator `t`.
    fn noise_terrain(
        &self,
        t: &TerrainGenerator,
        cx: i32,
        cz: i32,
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
    ) -> DecoChunk {
        // Structures active: beard of the referenced starts (except forced density).
        let own = match (&self.structures, structures) {
            (Some(sg), None) => self.beard(sg, cx, cz, &sg.references(cx, cz, t, &self.blocks)),
            _ => None,
        };
        let structures = structures.or_else(|| own.as_ref().map(|b| b as &dyn StructureDensity));
        self.noise_terrain_under(t, cx, cz, cache, structures)
    }

    /// Noise terrain of the chunk under the given structure density (beard), converted.
    fn noise_terrain_under(
        &self,
        t: &TerrainGenerator,
        cx: i32,
        cz: i32,
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
    ) -> DecoChunk {
        let mut p = t.generate(cx, cz, cache, structures);
        let c = self.convert_noise_terrain(t, &mut p, cache);
        if self.conversion.reuse_proto_buffer {
            p.recycle_blocks();
        }
        c
    }

    /// Beard of the chunk's terrain, from its references.
    fn beard(&self, sg: &StructureGen, cx: i32, cz: i32, references: &References) -> Option<Beard> {
        if self.reference_use.borrowed_starts {
            Beard::new(cx, cz, &referenced_starts(references), &sg.defs)
        } else {
            Beard::new(cx, cz, &referenced_starts_cloned(references), &sg.defs)
        }
    }

    /// New chunk at status `terrain` with its `structures` compound (`saved`: the compound of a
    /// proto-chunk read from disk, kept as is; without `References`, its references were not
    /// computed yet and are added, see [`with_references`]). Its references are walked once, for
    /// the beard of the terrain and for the compound, then handed back for
    /// [`Self::decorate_reusing`].
    pub fn terrain_with_structures(
        &self,
        cx: i32,
        cz: i32,
        cache: &BiomeCache,
        saved: Option<rc_proto::nbt::Nbt>,
    ) -> (DecoChunk, Option<TerrainReferences>) {
        let (Some(sg), Some(t), true) =
            (&self.structures, self.structure_terrain(), self.reference_use.one_walk_for_terrain)
        else {
            // Old path: a walk inside the terrain, another for the compound.
            let mut c = self.terrain(cx, cz, cache, None);
            c.structures = Some(match saved {
                Some(s) => with_references(s, || self.structures_nbt(cx, cz)),
                None => self.structures_nbt(cx, cz),
            });
            return (c, None);
        };
        // Counted before the walk: a clear during it must leave these references stale.
        let start_cache_clears = sg.starts_clears();
        let references = sg.references(cx, cz, t, &self.blocks);
        let mut c = match &self.kind {
            Kind::Noise(noise) => {
                let beard = self.beard(sg, cx, cz, &references);
                self.noise_terrain_under(noise, cx, cz, cache, beard.as_ref().map(|b| b as &dyn StructureDensity))
            }
            // Flat and debug worlds: the structures do not shape the terrain.
            Kind::Flat { .. } | Kind::Debug => self.terrain(cx, cz, cache, None),
        };
        let fresh = || crate::structure_nbt::chunk_structures_from(sg, cx, cz, t, &self.blocks, None, &references);
        c.structures = Some(match saved {
            Some(s) => with_references(s, fresh),
            None => fresh(),
        });
        let kept = self
            .reference_use
            .kept_for_decoration
            .then_some(TerrainReferences { chunk: (cx, cz), references, start_cache_clears });
        (c, kept)
    }

    /// Decoration chunk of the proto-chunk `p` of the noise generator `t`: network states,
    /// generation maps, biomes, fluid marks and final maps (public for the conversion bench).
    #[doc(hidden)]
    pub fn convert_noise_terrain(&self, t: &TerrainGenerator, p: &mut ProtoTerrain, cache: &BiomeCache) -> DecoChunk {
        let (cx, cz) = (p.cx, p.cz);
        let mut c = DecoChunk::new(cx, cz, self.min_y, self.height);
        let final_maps = self.convert_noise_blocks(&p.blocks, &mut c);
        for i in 0..256 {
            c.heights[Hm::WorldSurfaceWg as usize][i] = p.world_surface_wg[i] as i16;
            c.heights[Hm::OceanFloorWg as usize][i] = p.ocean_floor_wg[i] as i16;
        }
        match cache.chunks.get(&(cx, cz)) {
            Some(b) => c.biomes.copy_from_slice(&b.data),
            None => c.biomes.copy_from_slice(&t.chunk_biomes(cx, cz).data),
        }
        let mut each = std::mem::take(&mut p.block_biomes);
        if each.is_empty() {
            // A world outside the height of its noise.
            each = t.chunk_block_biomes((cx, cz), cache);
        }
        c.block_biomes = each.into_iter().map(Some).collect();
        for &m in &p.post_processing {
            let sec = (m >> 16) as i32;
            let (x, y, z) = ((m & 15) as i32, ((m >> 4) & 15) as i32, ((m >> 8) & 15) as i32);
            c.post_process.push([cx * 16 + x, self.min_y + sec * 16 + y, cz * 16 + z]);
        }
        match final_maps {
            FinalMapsToDo::Nothing => {}
            FinalMapsToDo::WalkBelow(top) if crate::opt::prime_one_walk() => {
                c.prime_many(&self.blocks, &FINAL_HMS, top);
            }
            FinalMapsToDo::WalkBelow(_) | FinalMapsToDo::WalkAll => c.prime_final_heightmaps(&self.blocks),
        }
        c
    }

    /// Network states of the terrain blocks `terrain` written into the new chunk `c`, on the
    /// paths of [`Self::conversion`].
    fn convert_noise_blocks(&self, terrain: &[BlockId], c: &mut DecoChunk) -> FinalMapsToDo {
        let o = self.conversion;
        let air = self.blocks.default_state(self.blocks.k.air);
        // Skipping a section of plain air is exact while plain air counts in no height map (true
        // with the game's tags, checked here once).
        let skip_air = o.skip_air_sections && self.final_map_bits[AIR as usize] == 0;
        if o.heightmaps_while_converting {
            c.convert_terrain_finding_final_maps(terrain, &self.to_state, &self.final_map_bits, air, skip_air, true);
            FinalMapsToDo::Nothing
        } else if skip_air {
            FinalMapsToDo::WalkBelow(c.convert_terrain_skipping_air(terrain, &self.to_state, air, true))
        } else {
            for (dst, &b) in c.blocks.iter_mut().zip(terrain) {
                *dst = self.to_state[b as usize];
            }
            FinalMapsToDo::WalkAll
        }
    }

    /// Regeneration generator below y = 0 (built at first need), and its state table.
    fn retro_gen(&self) -> Option<&RetroGen> {
        self.retro_gen
            .get_or_init(|| {
                let p = self.old_terrain_parts.as_ref().filter(|_| self.min_y < crate::decor_region::RETRO_BAND.1)?;
                let t = TerrainGenerator::retro(&p.0, &p.1, p.2.clone(), self.seed).ok()?;
                if t.biome_names != self.biome_names {
                    return None;
                }
                let to_state = (0..t.blocks.len())
                    .map(|i| self.blocks.state_from_str(t.blocks.name(i as u16)))
                    .collect::<Option<Vec<_>>>()?;
                Some((Box::new(t), to_state))
            })
            .as_ref()
    }

    /// Generator of the chunks that blend into old terrain (built at first need): the ordinary one
    /// with the blending functions, same blocks in the same order.
    fn blending_gen(&self) -> Option<&TerrainGenerator> {
        self.blending_gen
            .get_or_init(|| {
                let p = self.old_terrain_parts.as_ref()?;
                let height = (self.min_y, self.height);
                let t = TerrainGenerator::with_blending(&p.0, &p.1, p.2.clone(), self.seed, height, height, true).ok()?;
                let states: Option<Vec<State>> =
                    (0..t.blocks.len()).map(|i| self.blocks.state_from_str(t.blocks.name(i as u16))).collect();
                (t.biome_names == self.biome_names && states? == self.to_state).then(|| Box::new(t))
            })
            .as_deref()
    }

    /// Puts in `near` the biomes of `targets` and of the chunks around them as the chunks have
    /// them: those of an old chunk, those of the noise bent by the old terrain in reach elsewhere.
    /// `base`: the biomes of the source, already prepared for the same targets.
    pub fn prepare_biomes_near_old(
        &self,
        near: &mut BiomeCache,
        base: &BiomeCache,
        targets: &[(i32, i32)],
        old: &OldAround<'_>,
    ) {
        use rayon::prelude::*;
        let Kind::Noise(t) = &self.kind else { return };
        let around = |(x, z): (i32, i32), reach: i32| {
            (-reach..=reach).flat_map(move |dx| (-reach..=reach).map(move |dz| (x + dx, z + dz)))
        };
        let mut wanted: Vec<(i32, i32)> = targets.iter().flat_map(|&p| around(p, 1)).collect();
        wanted.retain(|p| !near.chunks.contains_key(p));
        wanted.sort_unstable();
        wanted.dedup();
        let made: Vec<_> = wanted
            .par_iter()
            .map(|&p| {
                let source = || t.chunk_biomes(p.0, p.1);
                let mut biomes = base.chunks.get(&p).cloned().unwrap_or_else(source);
                self.bend_biomes(p, &mut biomes, old);
                (p, biomes)
            })
            .collect();
        near.chunks.extend(made);
        for p in targets.iter().flat_map(|&p| around(p, 8)) {
            if let Some(&cave_biome) = base.carver.get(&p) {
                near.carver.insert(p, cave_biome);
            }
        }
    }

    /// The biomes chunk `at` really has, from those of the noise.
    fn bend_biomes(&self, at: (i32, i32), biomes: &mut ChunkBiomes, old: &OldAround<'_>) {
        let itself = old(at);
        if let Some(c) = itself.as_ref().filter(|c| !c.without_band) {
            biomes.data.copy_from_slice(&c.biomes);
            return;
        }
        if let Some(blend) = Blend::around(at, |p| old(p)?.edges.clone()) {
            blend.bend_biomes([at.0 * 4, biomes.min_qy, at.1 * 4], &mut biomes.data);
        }
        if let Some(c) = itself {
            self.keep_old_biomes(&c.biomes, &mut biomes.data);
        }
    }

    /// Regeneration below y = 0 of an old converted chunk (`retrogen`): biomes of
    /// the −64..−1 band (cave biomes of the noise kept, otherwise the old biome of the column at
    /// y = 0), terrain of the band (noise, surface, aquifers, caves) under the kept old blocks,
    /// old bedrock (y 0 to 4) changed to deepslate, columns without bedrock emptied over
    /// the band, height maps redone. The starts born in the band join the recorded ones and shape
    /// its terrain. A chunk without terrain gets a whole new one under its old biomes, one without
    /// decoration is an ordinary chunk from here on ([`OldStep`]). `None`: not a converted chunk,
    /// or generator without band below 0. `around`: the old chunks and the biomes around, for the
    /// blending; without it the chunk is made as if it was alone.
    pub fn retro_terrain(&self, old: &DecoChunk, around: Option<OldSurroundings<'_>>) -> Option<DecoChunk> {
        let retro = old.retro.as_ref()?;
        let (t, to_state) = self.retro_gen()?;
        let (lo, hi) = crate::decor_region::RETRO_BAND;
        if old.min_y != lo {
            return None;
        }
        let (cx, cz) = (old.cx, old.cz);
        let mut alone = BiomeCache::default();
        let (blend, biomes) = match around {
            Some(a) => (a.blend((cx, cz)), a.biomes),
            None => {
                self.prepare_biomes(&mut alone, &[(cx, cz)]);
                self.keep_old_biomes(&old.biomes, &mut alone.chunks.get_mut(&(cx, cz))?.data);
                (None, &alone)
            }
        };
        let mut c = old.clone();
        let references = self.add_structures(&mut c);
        let beard = self.structures.as_ref().zip(references).and_then(|(sg, r)| self.beard(sg, cx, cz, &r));
        let beard = beard.as_ref().map(|b| b as &dyn StructureDensity);
        if retro.reached == OldStep::NoTerrain {
            let mut whole = self.noise_terrain_blended((cx, cz), biomes, beard, blend)?;
            (whole.structures, whole.keep, whole.entities) = (c.structures, c.keep, c.entities);
            whole.end_retro();
            return Some(whole);
        }
        let mut p = t.generate_blended((cx, cz), biomes, beard, blend);
        let b = &self.blocks;
        if self.conversion.skip_air_sections {
            // The old blocks of the band are overwritten, plain air sections included.
            c.convert_terrain_skipping_air(&p.blocks, to_state, b.default_state(b.k.air), false);
        } else {
            for (dst, &id) in c.blocks.iter_mut().zip(&p.blocks) {
                *dst = to_state[id as usize];
            }
        }
        let band = 16 * ((hi - lo) >> 2) as usize;
        c.biomes[..band].copy_from_slice(&biomes.chunks.get(&(cx, cz))?.data[..band]);
        c.block_biomes.resize((c.height >> 4) as usize, None);
        // Above 0 too: an old chunk only knows the biomes of its cells.
        let below = ((hi - lo) >> 4) as usize;
        let made = std::mem::take(&mut p.block_biomes);
        for (i, (kept, new)) in c.block_biomes.iter_mut().zip(made).enumerate() {
            if i < below || kept.is_none() {
                *kept = Some(new);
            }
        }
        let deepslate = b.default_state(b.block_id("deepslate")?);
        let bedrock = b.block_id("bedrock")?;
        for y in 0..=4 {
            for z in 0..16 {
                for x in 0..16 {
                    let i = c.index(x, y, z);
                    if b.is(c.blocks[i], bedrock) {
                        c.blocks[i] = deepslate;
                    }
                }
            }
        }
        let air = b.default_state(b.k.air);
        for z in 0..16 {
            for x in 0..16 {
                if retro.hole(x, z) {
                    for y in lo..hi {
                        let i = c.index(x, y, z);
                        c.blocks[i] = air;
                    }
                }
            }
        }
        // Generation maps of the whole column, read from the final blocks: the game computes them
        // from the old blocks when it reads the chunk, only raises them while it fills the band,
        // then drops them to the bottom in an emptied column whose top was in the band; that ends
        // on the same heights.
        c.prime_maps(b, &[Hm::WorldSurfaceWg, Hm::OceanFloorWg]);
        for &m in &p.post_processing {
            let sec = (m >> 16) as i32;
            let (x, y, z) = ((m & 15) as i32, ((m >> 4) & 15) as i32, ((m >> 8) & 15) as i32);
            c.post_process.push([cx * 16 + x, lo + sec * 16 + y, cz * 16 + z]);
        }
        if self.conversion.reuse_proto_buffer {
            p.recycle_blocks();
        }
        c.prime_final_heightmaps(b);
        if retro.reached == OldStep::Terrain {
            c.end_retro();
        }
        Some(c)
    }

    /// Biomes of an old chunk whose part below 0 is being made, from those of the noise (`biomes`):
    /// down there the cave biomes stay, every other cell takes the old biome of its column at y = 0;
    /// above, all of them are the old ones.
    fn keep_old_biomes(&self, old: &[u16], biomes: &mut [u16]) {
        let retained: Vec<bool> =
            self.biome_names.iter().map(|n| RETAINED_RETRO_BIOMES.contains(&n.as_str())).collect();
        let layer = ((-self.min_y) >> 2) as usize * 16;
        let (band, above) = biomes.split_at_mut(layer);
        for (i, biome) in band.iter_mut().enumerate() {
            if !retained.get(usize::from(*biome)).copied().unwrap_or(false) {
                *biome = old[layer + i % 16];
            }
        }
        above.copy_from_slice(&old[layer..]);
    }

    /// Whole terrain of the chunk under the biomes `cache`, in the old terrain `blend`.
    fn noise_terrain_blended(
        &self,
        (cx, cz): (i32, i32),
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
        blend: Option<Arc<Blend>>,
    ) -> Option<DecoChunk> {
        let Kind::Noise(ordinary) = &self.kind else { return None };
        let t = if blend.is_some() { self.blending_gen().unwrap_or(ordinary) } else { ordinary };
        let mut p = t.generate_blended((cx, cz), cache, structures, blend);
        let c = self.convert_noise_terrain(t, &mut p, cache);
        if self.conversion.reuse_proto_buffer {
            p.recycle_blocks();
        }
        Some(c)
    }

    /// [`Self::terrain_with_structures`] of a chunk near old ones.
    pub fn terrain_near_old(
        &self,
        (cx, cz): (i32, i32),
        around: OldSurroundings<'_>,
        saved: Option<rc_proto::nbt::Nbt>,
    ) -> (DecoChunk, Option<TerrainReferences>) {
        // Counted before the walk: a clear during it must leave these references stale.
        let start_cache_clears = self.structures.as_ref().map(|sg| sg.starts_clears());
        let mut c = DecoChunk::new(cx, cz, self.min_y, 0);
        let references = self.add_structures(&mut c);
        let beard = self.structures.as_ref().zip(references.as_ref()).and_then(|(sg, r)| self.beard(sg, cx, cz, r));
        let beard = beard.as_ref().map(|b| b as &dyn StructureDensity);
        let Some(mut made) = self.noise_terrain_blended((cx, cz), around.biomes, beard, around.blend((cx, cz))) else {
            return self.terrain_with_structures(cx, cz, around.biomes, saved);
        };
        let mut fresh = || c.structures.take().unwrap_or_else(|| self.structures_nbt(cx, cz));
        made.structures = Some(match saved {
            Some(s) => with_references(s, fresh),
            None => fresh(),
        });
        let kept = start_cache_clears.zip(references).filter(|_| self.reference_use.kept_for_decoration).map(
            |(start_cache_clears, references)| TerrainReferences { chunk: (cx, cz), references, start_cache_clears },
        );
        (made, kept)
    }

    /// The starts born in the chunk `c` and its references to those around, added to its
    /// `structures` compound next to the recorded ones; returns the references.
    fn add_structures(&self, c: &mut DecoChunk) -> Option<References> {
        let (sg, t) = (self.structures.as_ref()?, self.structure_terrain()?);
        let references = sg.references(c.cx, c.cz, t, &self.blocks);
        let fresh = crate::structure_nbt::chunk_structures_from(sg, c.cx, c.cz, t, &self.blocks, None, &references);
        c.structures = Some(match c.structures.take() {
            Some(saved) => crate::structure_nbt::added_to_recorded(saved, fresh),
            None => fresh,
        });
        Some(references)
    }

    /// The seed may place a structure start in the chunk `chunk` (its biome may still refuse it).
    pub fn may_start_a_structure(&self, chunk: (i32, i32)) -> bool {
        let structures = self.structures.as_ref().zip(self.structure_terrain());
        structures.is_some_and(|(sg, t)| sg.any_structure_chunk(chunk.0, chunk.1, t))
    }

    /// The chunk `chunk` is on the disk: it holds the starts of its `structures` compound, told
    /// before anything around it is generated, and `drawn` of those of the seed.
    pub fn limit_starts(
        &self,
        chunk: (i32, i32),
        structures: Option<&rc_proto::nbt::Nbt>,
        drawn: crate::structure::DrawnStarts,
    ) {
        let Some((sg, t)) = self.structures.as_ref().zip(self.structure_terrain()) else { return };
        if sg.is_limited(chunk) {
            return;
        }
        let recorded =
            structures.map(|s| crate::structure_read::recorded_starts(sg, &self.blocks, chunk, s)).unwrap_or_default();
        // Most chunks: nothing recorded where nothing would be drawn.
        if !recorded.is_empty() || sg.any_structure_chunk(chunk.0, chunk.1, t) {
            sg.limit_starts(chunk, crate::structure::OldStarts { recorded, drawn });
        }
    }

    /// A new generator of the region of a chunk (`decor_region::region_random`).
    pub fn region_random(&self, cx: i32, cz: i32) -> crate::rng::Rng {
        let world = match &self.kind {
            Kind::Noise(t) => t.g.positional(),
            Kind::Flat { .. } | Kind::Debug => crate::rng::Rng::xoroshiro(self.seed).fork_positional(),
        };
        crate::decor_region::region_random(world, cx, cz)
    }

    /// Decorates the central chunk of the 3×3 (z then x increasing order, centre at 4).
    pub fn decorate(&self, chunks: [&mut DecoChunk; 9]) -> DecorStats {
        self.decorate_reusing(chunks, None)
    }

    /// [`Self::decorate`]; `kept`: references of the central chunk from
    /// [`Self::terrain_with_structures`], used instead of a new walk while they are still current.
    pub fn decorate_reusing(&self, chunks: [&mut DecoChunk; 9], kept: Option<&TerrainReferences>) -> DecorStats {
        let mut r = Region::new(chunks, &self.blocks, self.sea_level, self.seed);
        r.region_rng = self.region_random(r.cx, r.cz);
        let stats = if let Kind::Debug = self.kind {
            self.place_debug_states(&mut r);
            DecorStats::default()
        } else {
            r = r.with_generator(self.gen_min_y, self.gen_depth);
            self.place_features(&mut r, kept)
        };
        // The game adds these after the decoration step, whatever the generator.
        mark_old_chunk_borders(&mut r.chunks, &self.blocks);
        let centre = &mut r.chunks[4];
        if centre.retro.as_ref().is_some_and(|retro| retro.reached == OldStep::Decorated) {
            centre.end_retro();
        }
        stats
    }

    /// "Debug" world: the grid of every block state at y 70 over a barrier floor.
    fn place_debug_states(&self, r: &mut Region) {
        let (bx, bz) = (r.cx * 16, r.cz * 16);
        let b = &self.blocks;
        let (air, barrier) = (b.default_state(b.k.air), b.default_state(b.block_id("barrier").unwrap_or(b.k.air)));
        for x in 0..16 {
            for z in 0..16 {
                let (wx, wz) = (bx + x, bz + z);
                // "Debug" world: the game refuses any placement outside generation, post-processing
                // therefore changes nothing (no mark).
                r.set(wx, 60, wz, barrier, 2);
                r.set(wx, 70, wz, debug_state_at(wx, wz, b.state_count(), air), 2 | 16);
            }
        }
    }

    /// Decoration step of the central chunk of `r`: features, and the structures placed with them.
    fn place_features(&self, r: &mut Region, kept: Option<&TerrainReferences>) -> DecorStats {
        let Some(d) = &self.deco else { return DecorStats::default() };
        match (&self.structures, self.structure_terrain()) {
            (Some(sg), Some(t)) => {
                // Scattered pieces and shipwrecks only occupy their starting chunk and its
                // neighbours, always in the region of whoever places them: their recorded state
                // (kept height) is re-read before, the current state rewritten after, both on the
                // start lists held here, which the placement uses too. Another task's insertion
                // can empty the start cache at any time: a list it let go before this one was
                // taken holds other pieces, never restored, whose placement is not seen.
                // The spider corridors of a mineshaft come from farther: the caller has read back
                // the flag of those born outside the region (generation thread,
                // `read_back_far_corridors`), and writes it again after.
                let held: Vec<HeldStarts> = r
                    .chunks
                    .iter()
                    .filter_map(|c| {
                        let s = c.structures.as_ref()?;
                        let live =
                            crate::structure_nbt::placement_state_starts(sg, c.cx, c.cz, t, &self.blocks, s)?;
                        crate::structure_nbt::restore_placement_state_in(sg, &live, s);
                        Some(((c.cx, c.cz), live))
                    })
                    .collect();
                // Checked here, after the scattered pieces were re-read above: reading them can
                // clear the start cache.
                let kept = kept
                    .filter(|k| self.reference_use.kept_for_decoration && k.still_current(sg, (r.cx, r.cz)));
                let walked;
                let references = match kept {
                    Some(k) => &k.references,
                    None => {
                        walked = sg.references(r.cx, r.cz, t, &self.blocks);
                        &walked
                    }
                };
                let with_held = with_held_lists(references, &held);
                let references = with_held.as_ref().unwrap_or(references);
                let stats = if self.reference_use.borrowed_starts {
                    place_structures_while_decorating(d, r, sg, t, referenced_starts(references))
                } else {
                    place_structures_while_decorating(d, r, sg, t, referenced_starts_cloned(references))
                };
                // Only these chunks' compounds record pieces with a placement state.
                for c in r.chunks.iter_mut() {
                    if let Some((_, live)) = held.iter().find(|(p, _)| *p == (c.cx, c.cz))
                        && let Some(s) = &mut c.structures
                    {
                        crate::structure_nbt::refresh_placement_state_in(sg, live, s);
                    }
                }
                stats
            }
            _ => d.decorate(r),
        }
    }

    /// Origin chunk of the spawn (search on the climate noise; (0, 0) without target).
    pub fn spawn_chunk(&self) -> (i32, i32) {
        let Kind::Noise(t) = &self.kind else { return (0, 0) };
        if self.spawn_targets.is_empty() {
            return (0, 0);
        }
        let fitness = |x: i32, z: i32| -> i64 {
            let (qx, qz) = ((x >> 2) << 2, (z >> 2) << 2);
            let mut ctx = Ctx::uncached();
            let mut best = i64::MAX;
            for point in &self.spawn_targets {
                let mut f = 0i64;
                for &(sid, range) in point {
                    let v = quantize(t.g.value(sid, &mut ctx, qx, 0, qz));
                    let d = param_distance(range, v);
                    f = f.wrapping_add(d.wrapping_mul(d));
                }
                best = best.min(f);
            }
            let bias = i64::from(x) * i64::from(x) + i64::from(z) * i64::from(z);
            best.wrapping_mul(2048 * 2048).wrapping_add(bias)
        };
        let parallel = crate::opt::parallel_spawn_search();
        let mut best = ((0, 0), fitness(0, 0));
        for (max_r, step) in [(2048.0f32, 512.0f32), (512.0, 32.0)] {
            let points = spawn_spiral(best.0, max_r, step);
            // The points of a spiral do not depend on the scores: they can all be scored at once,
            // the strict comparison in spiral order below keeps the first best one either way.
            let scores: Vec<i64> = if parallel {
                use rayon::prelude::*;
                points.par_iter().map(|&(x, z)| fitness(x, z)).collect()
            } else {
                points.iter().map(|&(x, z)| fitness(x, z)).collect()
            };
            for (p, f) in points.into_iter().zip(scores) {
                if f < best.1 {
                    best = (p, f);
                }
            }
        }
        (best.0.0 >> 4, best.0.1 >> 4)
    }

    /// Fallback spawn height of the generator (the game: 64; flat world: top of the layers).
    pub fn spawn_height(&self) -> i32 {
        match &self.kind {
            Kind::Flat { layers, .. } => self.min_y + layers.len() as i32,
            _ => 64,
        }
    }
}

/// Decoration of the region's central chunk with the pieces of its referenced starts placed at
/// each step.
fn place_structures_while_decorating<S: Borrow<Start>>(
    d: &Decorator,
    r: &mut Region,
    sg: &StructureGen,
    t: &TerrainGenerator,
    referenced: Vec<(usize, Vec<S>)>,
) -> DecorStats {
    let mut place = |step: usize, cx: &mut crate::decor::Ctx, rng: &mut crate::decor_rng::DecoRng, seed: i64| {
        crate::structure_place::place_step(cx, sg, t, &referenced, step, rng, seed);
    };
    d.decorate_with(r, Some(&mut place))
}

/// Horizontal neighbours in the game's order (north, east, south, west): index in the 3×3 and
/// the edge columns of the centre that face it (x from, x to, z from, z to).
const SIDES: [(usize, [i32; 4]); 4] =
    [(1, [0, 15, 0, 0]), (5, [15, 15, 0, 15]), (7, [0, 15, 15, 15]), (3, [0, 0, 0, 15])];

/// Post-processing marks the game adds once a chunk converted from an old world (it keeps
/// `blending_data`) is decorated: leaves and fluids on four rows (just below, at the bottom, at the
/// top and just above its old height range), and on each side that borders a chunk of this
/// version, from the bottom of that range up to the surface. Their shape update at the full
/// chunk lets water flow and leaves count their distance across the seam. A chunk of this
/// version gets none.
fn mark_old_chunk_borders(chunks: &mut [&mut DecoChunk; 9], b: &Blocks) {
    let Some((old_min, old_max)) = chunks[4].old_generation_range() else { return };
    let new_sides = SIDES.map(|(i, _)| chunks[i].old_generation_range().is_none());
    let leaves = b.tag("minecraft:leaves");
    let c = &mut *chunks[4];
    let (x0, z0) = (c.cx * 16, c.cz * 16);
    for x in 0..16 {
        for z in 0..16 {
            for y in [old_min - 1, old_min, old_max, old_max + 1] {
                mark_border_block(c, b, leaves, [x0 + x, y, z0 + z]);
            }
        }
    }
    for (&(_, [x_from, x_to, z_from, z_to]), _) in SIDES.iter().zip(new_sides).filter(|(_, new)| *new) {
        for x in x_from..=x_to {
            for z in z_from..=z_to {
                let highest_block = i32::from(c.heights[Hm::MotionBlocking as usize][(x + 16 * z) as usize]) - 1;
                for y in old_min..old_max.min(highest_block) + 1 {
                    mark_border_block(c, b, leaves, [x0 + x, y, z0 + z]);
                }
            }
        }
    }
}

/// One cell of [`mark_old_chunk_borders`]: marked once for leaves and once more for a fluid (so
/// twice for waterlogged leaves, as the game's list keeps both).
fn mark_border_block(c: &mut DecoChunk, b: &Blocks, leaves: Option<u16>, p: [i32; 3]) {
    if p[1] < c.min_y || p[1] >= c.min_y + c.height {
        return;
    }
    let s = c.blocks[c.index(p[0], p[1], p[2])];
    if leaves.is_some_and(|t| b.in_tag(s, t)) {
        c.post_process.push(p);
    }
    if b.fluid(s) != 0 {
        c.post_process.push(p);
    }
}

/// `structures` compound read from a proto-chunk: kept as is, except that a compound without
/// `References` (saved at status `structure_starts`, before its reference step: the reader leaves
/// them out) gets those of `fresh`, as the game adds them when it carries on with that chunk. Its
/// recorded starts stay.
fn with_references(saved: rc_proto::nbt::Nbt, fresh: impl FnOnce() -> rc_proto::nbt::Nbt) -> rc_proto::nbt::Nbt {
    use rc_proto::nbt::Nbt;
    match saved {
        Nbt::Compound(mut fields) if !fields.iter().any(|(k, _)| k == "References") => {
            if let Nbt::Compound(new) = fresh()
                && let Some(refs) = new.into_iter().find(|(k, _)| k == "References")
            {
                fields.insert(0, refs);
            }
            Nbt::Compound(fields)
        }
        other => other,
    }
}

/// A chunk and its start list, held for the whole placement.
type HeldStarts = ((i32, i32), Arc<Vec<Start>>);

/// `references` with each list born in a chunk of `held` replaced by the held list, when the walk
/// handed out another one (the start cache was emptied since it was taken: its pieces are fresh
/// copies that never received the restored state); `None` when every such list is already held.
fn with_held_lists(references: &References, held: &[HeldStarts]) -> Option<References> {
    let held_for = |list: &Arc<Vec<Start>>| {
        let s = list.first()?;
        held.iter().find(|(p, _)| *p == (s.cx, s.cz)).map(|(_, h)| h)
    };
    let stale = |list: &&Arc<Vec<Start>>| held_for(list).is_some_and(|h| !Arc::ptr_eq(h, list));
    if held.is_empty() || !references.values().flatten().any(|l| stale(&l)) {
        return None;
    }
    Some(
        references
            .iter()
            .map(|(&k, lists)| (k, lists.iter().map(|l| held_for(l).unwrap_or(l).clone()).collect()))
            .collect(),
    )
}

#[cfg(test)]
#[path = "generator_sharing_tests.rs"]
mod generator_sharing_tests;

#[cfg(test)]
#[path = "near_old_tests.rs"]
mod near_old_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Grid of the "debug" world: odd positive cells, index x·width + z, air elsewhere
    /// and past the last state (width and height rounded up in floating point).
    #[test]
    fn debug_grid_layout() {
        let n = 30_000;
        let width = (n as f32).sqrt().ceil() as i32;
        assert_eq!(width, 174);
        let air = 0;
        assert_eq!(debug_state_at(1, 1, n, air), 0);
        assert_eq!(debug_state_at(1, 3, n, air), 1);
        assert_eq!(debug_state_at(3, 1, n, air), width as State);
        assert_eq!(debug_state_at(2, 3, n, air), air);
        assert_eq!(debug_state_at(-1, 3, n, air), air);
        assert_eq!(debug_state_at(0, 3, n, air), air);
        // One row of cells per row of the grid: 173 rows of 174 states.
        assert_eq!(debug_state_at(1, 2 * 172 + 1, n, air), 172);
        assert_eq!(debug_state_at(1, 2 * 173 + 1, n, air), air);
        // Last partial row: indices outside the list = air.
        let last = (n as i32 - 1) / width;
        assert_eq!(debug_state_at(last * 2 + 1, (n as i32 - 1 - last * width) * 2 + 1, n, air), (n - 1) as State);
        assert_eq!(debug_state_at(last * 2 + 1, (width - 1) * 2 + 1, n, air), air);
    }

    use crate::structure::tests::{dim, world_data};
    use rc_proto::nbt::Nbt;

    fn flat(layers: &[(&str, i32)]) -> GenSpec {
        GenSpec::Flat(FlatSpec { layers: layers.iter().map(|&(n, k)| (n.to_owned(), k)).collect(), ..FlatSpec::classic() })
    }

    /// Flat layers the game refuses to read are refused before being expanded block by block:
    /// a total above 4064 (the limit itself is accepted), a negative thickness, a huge one.
    #[test]
    fn flat_layers_beyond_the_height_span_are_refused() {
        let Some(w) = world_data() else { return };
        let made = |layers: &[(&str, i32)]| DimGen::new(w, &flat(layers), "minecraft:overworld", 0).is_ok();
        assert!(made(&[("minecraft:stone", 4000), ("minecraft:dirt", 64)]));
        assert!(!made(&[("minecraft:stone", 4000), ("minecraft:dirt", 65)]));
        assert!(!made(&[("minecraft:stone", -1)]));
        assert!(!made(&[("minecraft:stone", i32::MAX)]));
    }

    /// A proto-chunk's compound without `References` (saved before its reference step) keeps its
    /// starts and gets the references of a new chunk; one with references keeps them, on both
    /// paths of the terrain.
    #[test]
    fn saved_starts_get_their_missing_references() {
        let Some(w) = world_data() else { return };
        let mut dg = dim(w, None);
        let (x, z) = (-40..40)
            .flat_map(|x| (-40..40).map(move |z| (x, z)))
            .find(|&(x, z)| !dg.structure_starts(x, z).is_empty())
            .expect("a start near the origin");
        let fresh = dg.structures_nbt(x, z);
        assert!(matches!(fresh.get("References"), Some(Nbt::Compound(r)) if !r.is_empty()), "{fresh:?}");
        let Nbt::Compound(fields) = fresh.clone() else { unreachable!() };
        let without = Nbt::Compound(fields.iter().filter(|(k, _)| k != "References").cloned().collect());
        let empty = Nbt::Compound(
            fields.into_iter().map(|(k, v)| if k == "References" { (k, Nbt::Compound(Vec::new())) } else { (k, v) }).collect(),
        );
        let cache = BiomeCache::default();
        for one_walk in [true, false] {
            dg.reference_use.one_walk_for_terrain = one_walk;
            let got = dg.terrain_with_structures(x, z, &cache, Some(without.clone())).0.structures.unwrap();
            assert_eq!(got.get("References"), fresh.get("References"), "one walk {one_walk}");
            assert_eq!(got.get("starts"), without.get("starts"), "one walk {one_walk}");
            let kept = dg.terrain_with_structures(x, z, &cache, Some(empty.clone())).0.structures.unwrap();
            assert_eq!(kept, empty, "one walk {one_walk}");
        }
    }

    /// Regeneration below y = 0: the generation maps are those of the whole final column (old
    /// blocks above y = 0 included), and a column emptied over the band with no old block above
    /// is at the bottom.
    #[test]
    fn regeneration_below_zero_generation_maps_follow_the_column() {
        let Some(w) = world_data() else { return };
        let spec = GenSpec::Noise {
            settings: "minecraft:overworld".into(),
            source: SourceSpec::MultiNoise("minecraft:overworld".into()),
        };
        let dg = DimGen::new(w, &spec, "minecraft:overworld", 1).unwrap();
        let mut cache = BiomeCache::default();
        dg.prepare_biomes(&mut cache, &[(0, 0)]);
        let mut old = dg.terrain(0, 0, &cache, None);
        let air = dg.blocks.default_state(dg.blocks.k.air);
        for y in 0..old.min_y + old.height {
            let i = old.index(0, y, 0);
            old.blocks[i] = air;
        }
        old.retro = Some(crate::decor_region::Retro { missing_bedrock: vec![1, 0, 0, 0], ..Default::default() });
        let c = dg.retro_terrain(&old, None).expect("regeneration");
        for hm in [Hm::WorldSurfaceWg, Hm::OceanFloorWg] {
            assert_eq!(i32::from(c.heights[hm as usize][0]), c.min_y, "{hm:?}: emptied column");
            let kept = 5 + 5 * 16;
            assert!(c.heights[hm as usize][kept] > 0, "{hm:?}: {} under the old terrain", c.heights[hm as usize][kept]);
        }
    }

    /// The biomes the part below 0 of an old world keeps are those of the game's tag.
    #[test]
    fn biomes_kept_below_zero_are_those_of_the_tag() {
        let Some(w) = world_data() else { return };
        let names = dim(w, Some(1)).biome_names.clone();
        let tag = crate::json::Json::Str("#minecraft:generated_in_below_zero_retrogen".into());
        let kept = crate::structure::biome_set(&w.decor, Some(&tag), &names);
        let ours: Vec<bool> = names.iter().map(|n| super::RETAINED_RETRO_BIOMES.contains(&n.as_str())).collect();
        assert_eq!(ours.iter().filter(|k| **k).count(), 5, "all of them are generated");
        assert_eq!(ours, kept);
    }

    /// The start cache emptied at each insertion (another task's work, here made constant), on a
    /// swamp hut: the list its decoration holds stays the cache's, and the height kept when the hut
    /// was placed is recorded.
    #[test]
    fn placement_state_recorded_when_the_start_cache_empties() {
        let Some(w) = world_data() else { return };
        let mut dg = dim(w, Some(12345));
        let sg = Arc::get_mut(dg.structures.as_mut().unwrap()).unwrap();
        // One table: any insertion empties the whole cache.
        sg.reset_start_cache(false);
        sg.set_start_table_capacity(0);
        let (sg, t) = (dg.structures.clone().unwrap(), dg.structure_terrain().unwrap());
        let (cx, cz) = (0..200)
            .flat_map(|r: i32| {
                (-r..=r).flat_map(move |x| (-r..=r).map(move |z| (x, z))).filter(move |(x, z)| x.abs() == r || z.abs() == r)
            })
            .find(|&(x, z)| {
                let starts = dg.structure_starts(x, z);
                starts.iter().any(|s| sg.defs[s.structure].id == "minecraft:swamp_hut")
            })
            .expect("a swamp hut");
        // The list held stays through the emptyings of a whole walk; let go, it leaves.
        let held = dg.structure_starts(cx, cz);
        let alone = Arc::downgrade(&held);
        drop(sg.references(cx, cz, t, &dg.blocks));
        assert!(Arc::ptr_eq(&held, &dg.structure_starts(cx, cz)), "a held list left the cache");
        drop(held);
        drop(sg.references(cx + 40, cz, t, &dg.blocks));
        assert!(alone.upgrade().is_none(), "a list nobody holds stayed in the cache");
        let ring: [(i32, i32); 9] = std::array::from_fn(|i| (cx + i as i32 % 3 - 1, cz + i as i32 / 3 - 1));
        let mut cache = BiomeCache::default();
        dg.prepare_biomes(&mut cache, &ring);
        let mut chunks = ring.map(|(x, z)| {
            let mut c = dg.terrain(x, z, &cache, None);
            c.structures = Some(dg.structures_nbt(x, z));
            c
        });
        let height = |c: &DecoChunk| {
            let start = c.structures.as_ref()?.get("starts")?.get("minecraft:swamp_hut")?;
            let Some(Nbt::List(children)) = start.get("Children") else { return None };
            children[0].get("HPos").and_then(Nbt::as_i64)
        };
        assert_eq!(height(&chunks[4]), Some(-1), "recorded before any placement");
        dg.decorate(chunks.each_mut());
        assert!(height(&chunks[4]).is_some_and(|h| h >= 0), "kept height not recorded: {:?}", chunks[4].structures);
    }

    /// An igloo is drawn at height 90 and goes down to the ground when it is placed: its box is
    /// recorded there, its position stays.
    #[test]
    fn an_igloo_is_recorded_where_it_was_placed() {
        let Some(w) = world_data() else { return };
        let dg = dim(w, Some(1234));
        // A place the real game was asked about.
        let ring: [(i32, i32); 9] = std::array::from_fn(|i| (-79 + i as i32 % 3 - 1, 35 + i as i32 / 3 - 1));
        let mut cache = BiomeCache::default();
        dg.prepare_biomes(&mut cache, &ring);
        let mut chunks = ring.map(|(x, z)| {
            let mut c = dg.terrain(x, z, &cache, None);
            c.structures = Some(dg.structures_nbt(x, z));
            c
        });
        let recorded = |c: &DecoChunk| {
            let start = c.structures.as_ref()?.get("starts")?.get("minecraft:igloo")?;
            let Some(Nbt::List(children)) = start.get("Children") else { return None };
            let Some(Nbt::IntArray(bb)) = children[0].get("BB") else { return None };
            Some((bb.clone(), children[0].get("TPY").and_then(Nbt::as_i64)))
        };
        assert_eq!(recorded(&chunks[4]), Some((vec![-1264, 90, 563, -1258, 94, 570], Some(90))));
        dg.decorate(chunks.each_mut());
        assert_eq!(recorded(&chunks[4]), Some((vec![-1264, 66, 563, -1258, 70, 570], Some(90))));
    }
}
