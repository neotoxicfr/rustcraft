//! `terrain` step of a chunk (spec generation-terrain § 1, § 3, § 4, § 7): filling by the
//! noise and the aquifers, surface rules, carved caves. Same seed → same blocks as the game.
//!
//! A [`TerrainGenerator`] is prepared once per dimension and seed; it is shareable between
//! threads. Each chunk has its own sampling context (caches) and its calls follow the game's order,
//! which guarantees bit-for-bit identical values.

use std::sync::Arc;

use hashbrown::HashMap;

use rayon::prelude::*;

use crate::aquifer::{Aquifer, AquiferConfig, FluidPicker, SurfaceLevelTile, SurfaceLevelTiles};
use crate::biome::{BiomeSource, ChunkBiomes, Searcher};
use crate::blend::Blend;
use crate::carver::{
    Carver, CarvingMask, CarvingSabotage, LargeFeatureSeed, Target, large_feature_random,
};
use crate::data::{DataPack, full_id};
use crate::density::{Binary, Df, Resolver, Simple};
use crate::json::Json;
use crate::material::{BiomeView, Env, GenContext, MaterialSystem, possible_biomes};
use crate::palette::{AIR, BlockId, BlockTable};
use crate::proto::ProtoTerrain;
use crate::sampler::Ctx;
use crate::volume::Volume;
use crate::{Error, Generator};

/// Contribution of the structures to the final density ("beardifier", spec § 9): interface for the
/// structures part, not implemented here. It adds to the density buffer of the filling
/// volume (indices of [`Volume::index`]); without structure, nothing is added (value 0).
pub trait StructureDensity: Sync {
    fn add_to_volume(&self, out: &mut [f32], v: &Volume);
}

/// Sub-steps of `terrain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Fill,
    Surface,
    Carvers,
}

/// World height of a dimension (dimension type): `min_y`, `height`.
pub fn world_height(dimension: &str) -> (i32, i32) {
    crate::data::with_full_id(dimension, |d| match d {
        "minecraft:the_nether" | "minecraft:the_end" => (0, 256),
        _ => (-64, 384),
    })
}

/// Optimised paths of the terrain. Default: `RUSTCRAFT_OPT_*` switches read at startup
/// ([`crate::opt`]); the equivalence tests set them to compare old and new path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainOpts {
    /// Identifiers dirt, grass, mycelium, water and lava resolved once.
    pub ids: bool,
    /// Filling: window of the aquifer cells per column.
    pub aq_colwin: bool,
    /// Filling: 4 nearest through branchless network (with `aq_colwin`).
    pub aq_net: bool,
    /// Filling: positive density tested before the aquifer.
    pub aq_pretest: bool,
    /// Base height: density by slices, stop at the first block found.
    pub baseh_lazy: bool,
    /// Base height: shared memo.
    pub baseh_memo: bool,
    /// Caves: vertical difference per y precomputed.
    pub carver_yd: bool,
    /// Canyons: width buffer reused.
    pub carver_widths: bool,
    /// Caves: carvings recorded per source and replayed.
    pub carver_replay: bool,
    /// Caves (with `carver_replay`): sources whose starting draw fails skipped before the cache.
    pub carver_start_pretest: bool,
    /// Caves (with `carver_replay`): records whose ellipsoids all miss the chunk not replayed.
    pub carver_reach_box: bool,
    /// Caves: mask read back by runs, a word at a time.
    pub carving_mask_read_by_runs: bool,
    /// Caves: top material under the grass read from the chunk biomes around (the source outside
    /// them) instead of the source alone.
    pub cave_top_from_chunk_biomes: bool,
    /// Biomes of a batch: cave biomes in a dense tile over the batch's rectangle.
    pub batch_biome_tile: bool,
    /// Biomes of a batch: one parallel pass for both kinds.
    pub merged_biome_phase: bool,
    /// Filling: blocks written without reading the old one, generation maps found per column.
    pub fill_column_tracking: bool,
    /// Aquifers: preliminary surface levels computed once per tile when a batch is prepared.
    pub aquifer_surface_tiles: bool,
    /// Aquifers (with `aquifer_surface_tiles`): the tiles keep the 2D climate under their levels
    /// and the chunks' contexts start with it. Read when the batch is prepared.
    pub shared_climate_tiles: bool,
}

impl TerrainOpts {
    pub const OLD: TerrainOpts = TerrainOpts {
        ids: false,
        aq_colwin: false,
        aq_net: false,
        aq_pretest: false,
        baseh_lazy: false,
        baseh_memo: false,
        carver_yd: false,
        carver_widths: false,
        carver_replay: false,
        carver_start_pretest: false,
        carver_reach_box: false,
        carving_mask_read_by_runs: false,
        cave_top_from_chunk_biomes: false,
        batch_biome_tile: false,
        merged_biome_phase: false,
        fill_column_tracking: false,
        aquifer_surface_tiles: false,
        shared_climate_tiles: false,
    };
    pub const NEW: TerrainOpts = TerrainOpts {
        ids: true,
        aq_colwin: true,
        aq_net: true,
        aq_pretest: true,
        baseh_lazy: true,
        baseh_memo: true,
        carver_yd: true,
        carver_widths: true,
        carver_replay: true,
        carver_start_pretest: true,
        carver_reach_box: true,
        carving_mask_read_by_runs: true,
        cave_top_from_chunk_biomes: true,
        batch_biome_tile: true,
        merged_biome_phase: true,
        fill_column_tracking: true,
        aquifer_surface_tiles: true,
        shared_climate_tiles: true,
    };

    pub fn from_env() -> Self {
        use crate::opt;
        TerrainOpts {
            ids: opt::terrain_ids(),
            aq_colwin: opt::aq_colwin(),
            aq_net: opt::aq_simd(),
            aq_pretest: opt::aq_pretest(),
            baseh_lazy: opt::baseh_lazy(),
            baseh_memo: opt::baseh_memo(),
            carver_yd: opt::carver_yd(),
            carver_widths: opt::carver_widths(),
            carver_replay: opt::carver_replay(),
            carver_start_pretest: opt::carver_start_pretest(),
            carver_reach_box: opt::carver_reach_box(),
            carving_mask_read_by_runs: opt::carving_mask_read_by_runs(),
            cave_top_from_chunk_biomes: opt::cave_top_from_chunk_biomes(),
            batch_biome_tile: opt::batch_biome_tile(),
            merged_biome_phase: opt::merged_biome_phase(),
            fill_column_tracking: opt::fill_column_tracking(),
            aquifer_surface_tiles: opt::aquifer_surface_tiles(),
            shared_climate_tiles: opt::shared_climate_tiles(),
        }
    }
}

/// Runs `f` with a fresh context (caches, spare buffers) for the chunk.
fn with_eval_context<R>(f: impl FnOnce(&mut Ctx) -> R) -> R {
    f(&mut Ctx::cached())
}

/// Identifiers resolved once (`TerrainOpts::ids`).
#[derive(Debug, Clone, Copy)]
struct TerrainIds {
    lava: BlockId,
    water: BlockId,
    dirt: Option<BlockId>,
    grass: Option<BlockId>,
    mycelium: Option<BlockId>,
}

impl TerrainIds {
    fn resolve(b: &BlockTable) -> Self {
        TerrainIds {
            lava: b.get("minecraft:lava").unwrap_or(AIR),
            water: b.get("minecraft:water").unwrap_or(AIR),
            dirt: b.get("minecraft:dirt"),
            grass: b.get("minecraft:grass_block"),
            mycelium: b.get("minecraft:mycelium"),
        }
    }
}

/// What the filling needs to know of a placed block.
#[derive(Debug, Clone, Copy)]
struct FillFacts {
    /// Counts in its section and in `WORLD_SURFACE_WG` (cave and void air do not).
    not_air: bool,
    /// Counts in `OCEAN_FLOOR_WG`.
    blocks_motion: bool,
    has_fluid: bool,
}

impl FillFacts {
    #[inline]
    fn of(b: &BlockTable, s: BlockId) -> Self {
        FillFacts { not_air: !b.is_air(s), blocks_motion: b.blocks_motion(s), has_fluid: b.has_fluid(s) }
    }
}

/// Highest block of a column that counts for each generation map, as the filling walks it down.
#[derive(Debug, Default)]
struct ColumnTops {
    highest_not_air: Option<i32>,
    highest_blocking_motion: Option<i32>,
}

impl ColumnTops {
    /// Block at `y`, below every block recorded so far: only the first one that counts is kept.
    #[inline]
    fn record(&mut self, y: i32, facts: FillFacts) {
        if facts.not_air {
            self.highest_not_air.get_or_insert(y);
        }
        if facts.blocks_motion {
            self.highest_blocking_motion.get_or_insert(y);
        }
    }
}

/// Memo of the base heights: 16 tables under lock, cleared beyond `BASEH_MEMO_CAP` entries
/// each (≈ 16 × 4,096 × 16 bytes at most).
const BASEH_MEMO_CAP: usize = 4096;

type BaseHeightShard = HashMap<(i32, i32, bool), i32>;

#[derive(Debug, Default)]
struct BaseHeightMemo {
    shards: [std::sync::Mutex<BaseHeightShard>; 16],
    calls: std::sync::atomic::AtomicU64,
    hits: std::sync::atomic::AtomicU64,
    probes: std::sync::atomic::AtomicU64,
    probe_hits: std::sync::atomic::AtomicU64,
}

impl BaseHeightMemo {
    /// The top probe is worth it: fewer than 64 attempts, or at least one success in 4.
    fn probe_worth(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        let n = self.probes.load(Relaxed);
        n < 64 || self.probe_hits.load(Relaxed) * 4 >= n
    }

    fn probe(&self, hit: bool) {
        use std::sync::atomic::Ordering::Relaxed;
        self.probes.fetch_add(1, Relaxed);
        if hit {
            self.probe_hits.fetch_add(1, Relaxed);
        }
    }
}

/// Terrain generator of a dimension.
#[derive(Debug)]
pub struct TerrainGenerator {
    pub g: Generator,
    pub blocks: BlockTable,
    pub source: BiomeSource,
    pub biome_names: Vec<String>,
    pub zoom_seed: i64,
    pub world_min_y: i32,
    pub world_height: i32,
    pub gc: GenContext,
    picker: FluidPicker,
    aquifer: Option<AquiferConfig>,
    /// The preliminary surface level of a quart depends on nothing but its position: neighbouring
    /// chunks can share it (`aquifer_surface_tiles`). False without noise aquifers.
    surface_levels_shareable: bool,
    /// Caches under the preliminary surface level whose values a surface tile keeps for the
    /// chunks' contexts (`shared_climate_tiles`); empty when the levels cannot be shared.
    surface_climate_caches: Vec<u32>,
    pub material: MaterialSystem,
    carvers: Vec<Carver>,
    biome_carvers: Vec<Vec<u16>>,
    default_block: BlockId,
    beard_ok: bool,
    /// Flat world: column of the layers from the world bottom (heights and base columns of the
    /// structures); `None` for a noise world.
    flat: Option<Vec<BlockId>>,
    /// Blocks protected at the top of the generator against the caves (7; 0 for the regeneration
    /// below y = 0 of a converted chunk).
    protect_top: i32,
    /// Optimised paths (default switches).
    pub opts: TerrainOpts,
    ids: TerrainIds,
    /// Height of the slices of the lazy base height: common multiple of the interpolation
    /// cell heights (aligned slices = same values as the full volume).
    lazy_step: i32,
    /// Cells per slice of the lazy base height (setting measured on the micro-bench).
    #[doc(hidden)]
    pub lazy_cells: i32,
    /// Splitting of the lazy base height (0 fixed, 1 doubling, 2 probe then rest,
    /// 3 adaptive probe).
    #[doc(hidden)]
    pub lazy_mode: u8,
    baseh: BaseHeightMemo,
    replay: crate::carver::ReplayCache,
    /// Randomness of each cave rank before the source is mixed in (start pre-test), one more
    /// than the longest cave list (the test sabotage draws the next rank).
    cave_rank_seeds: Vec<LargeFeatureSeed>,
}

/// Biomes needed by the terrain of a set of chunks: biomes of the chunks (and neighbours) and
/// "cave" biome of the source chunks (within ±8).
#[derive(Debug, Default)]
pub struct BiomeCache {
    pub chunks: HashMap<(i32, i32), ChunkBiomes>,
    pub carver: HashMap<(i32, i32), u16>,
    /// Cave biomes of the sources of the last batch prepared, dense over the batch's rectangle
    /// (`batch_biome_tile`); `carver` keeps them from one batch to the next.
    pub carver_tile: SourceBiomeTile,
    /// Preliminary surface levels read by the aquifers of the chunks prepared so far
    /// (`aquifer_surface_tiles`), 1 KiB per tile of 4 × 4 chunks, and as much per climate cache
    /// kept with them (`shared_climate_tiles`); dropped with the cache.
    pub surface_tiles: SurfaceLevelTiles,
    /// `chunks` holds the biomes the chunks really have, next to old terrain, and not those of the
    /// source: the top material of the caves, which reads the source, does not look there.
    pub as_they_are: bool,
}

/// Sources a target chunk reads the caves of: up to 8 chunks away in x and z.
const CAVE_SOURCE_REACH: i32 = 8;

/// A batch tile is used while its rectangle holds at most 4 times the sources its targets read
/// (`(2 · 8 + 1)²` each); a batch spread wider goes through the hash maps.
const TILE_AREA_PER_TARGET: usize = 4 * 17 * 17;

/// A batch computes new surface tiles while it needs at most this many per target. A tile costs
/// about what one chunk saves (≈ 130 µs against the ≈ 165 µs of a chunk's own window and far
/// surface reads, micro-bench), and a chunk far from every tile needs 4 to 6 of them: prepared
/// alone it took 15 to 21 % longer to prepare and fill. Two per target lets through every batch
/// of 5 chunks side by side or more (they need 9 tiles at most), and a lone chunk next to terrain
/// already prepared.
const MOST_NEW_SURFACE_TILES_PER_TARGET: usize = 2;

/// Rectangle of chunk positions, walked row by row (z major, x minor).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChunkRect {
    pub min_x: i32,
    pub min_z: i32,
    /// Extent in x and in z (0 = empty).
    pub width: i32,
    pub depth: i32,
}

impl ChunkRect {
    /// Smallest rectangle holding every position of `list` grown by `margin` on each side,
    /// `None` for an empty list.
    pub fn around(list: &[(i32, i32)], margin: i32) -> Option<ChunkRect> {
        let &(x0, z0) = list.first()?;
        let (mut min_x, mut max_x, mut min_z, mut max_z) = (x0, x0, z0, z0);
        for &(x, z) in list {
            (min_x, max_x, min_z, max_z) = (min_x.min(x), max_x.max(x), min_z.min(z), max_z.max(z));
        }
        Some(ChunkRect {
            min_x: min_x - margin,
            min_z: min_z - margin,
            width: max_x - min_x + 1 + 2 * margin,
            depth: max_z - min_z + 1 + 2 * margin,
        })
    }

    pub fn area(&self) -> usize {
        self.width as usize * self.depth as usize
    }

    /// Index of (x, z), `None` outside.
    #[inline]
    pub fn index(&self, x: i32, z: i32) -> Option<usize> {
        let (dx, dz) = (x - self.min_x, z - self.min_z);
        ((0..self.width).contains(&dx) && (0..self.depth).contains(&dz)).then(|| (dz * self.width + dx) as usize)
    }

    /// Position of the index `i`.
    #[inline]
    pub fn position(&self, i: usize) -> (i32, i32) {
        (self.min_x + i as i32 % self.width, self.min_z + i as i32 / self.width)
    }
}

/// Cave biomes of source chunks over a rectangle, [`SourceBiomeTile::UNKNOWN`] where no target
/// of the batch needed the source.
#[derive(Debug, Default)]
pub struct SourceBiomeTile {
    rect: ChunkRect,
    biomes: Vec<u16>,
}

impl SourceBiomeTile {
    const UNKNOWN: u16 = u16::MAX;

    /// Cave biome of the source (x, z) if the tile holds it.
    #[inline]
    pub fn get(&self, x: i32, z: i32) -> Option<u16> {
        let b = self.biomes[self.rect.index(x, z)?];
        (b != Self::UNKNOWN).then_some(b)
    }
}

/// What a batch computes before its terrain: biomes of chunks, cave biomes of sources, and
/// surface tiles of the aquifers.
#[derive(Debug, Default)]
struct BatchPreparation {
    chunk_biomes: Vec<((i32, i32), ChunkBiomes)>,
    source_biomes: Vec<((i32, i32), u16)>,
    surface_tiles: Vec<((i32, i32), SurfaceLevelTile)>,
}

impl TerrainGenerator {
    /// From a world preset (`minecraft:normal`, `large_biomes`, `amplified`…) and a
    /// dimension (`minecraft:overworld`, `the_nether`, `the_end`).
    pub fn from_preset(pack: &DataPack, preset: &str, dimension: &str, seed: i64) -> Result<Self, Error> {
        let (source, settings) = BiomeSource::from_preset(pack, preset, dimension)?;
        let (min_y, height) = world_height(dimension);
        Self::new(pack, &settings, source, seed, min_y, height)
    }

    pub fn new(
        pack: &DataPack,
        settings_id: &str,
        source: BiomeSource,
        seed: i64,
        world_min_y: i32,
        world_height: i32,
    ) -> Result<Self, Error> {
        Self::with_blending(pack, settings_id, source, seed, (world_min_y, world_height), false)
    }

    /// [`Self::new`]; `blends`: for the chunks next to old terrain ([`Self::generate_blended`]).
    pub fn with_blending(
        pack: &DataPack,
        settings_id: &str,
        source: BiomeSource,
        seed: i64,
        (world_min_y, world_height): (i32, i32),
        blends: bool,
    ) -> Result<Self, Error> {
        let mut g = Generator::new_blending(pack, settings_id, seed, blends)?;
        let mut blocks = BlockTable::new(pack);
        let s = g.settings.clone();
        // What the noise leaves solid stays unnamed until the material rules give it a block: stone
        // stands for it meanwhile (no rule of the game leaves a solid cell without a block).
        let default_block = blocks.intern("minecraft:stone");
        let default_fluid = blocks.intern(&s.default_fluid);
        let lava = blocks.intern("minecraft:lava");
        blocks.intern("minecraft:water");
        let gc = GenContext { min_y: world_min_y.max(s.min_y), depth: world_height.min(s.height), sea: s.sea_level };
        let aquifer = match &s.aquifers {
            Some(a) => {
                let mut f = |k: &str| -> Result<crate::sampler::Sid, Error> {
                    let d = crate::density::parse(a.get(k).ok_or_else(|| Error::Format(format!("aquifers.{k}")))?)?;
                    g.compile_function(&d)
                };
                Some(AquiferConfig {
                    barrier: f("barrier")?,
                    floodedness: f("fluid_level_floodedness")?,
                    spread: f("fluid_level_spread")?,
                    lava: f("lava")?,
                    exclusion: f("exclusion")?,
                    surface_level: f("surface_level")?,
                    random: g.positional().from_hash_of("minecraft:aquifer").fork_positional(),
                })
            }
            None => None,
        };
        let surface_levels_shareable =
            aquifer.is_some_and(|a| g.program.value_depends_only_on_position(a.surface_level));
        let surface_climate_caches = match aquifer {
            Some(a) if surface_levels_shareable => g.program.caches_with_exact_input_under(a.surface_level),
            _ => Vec::new(),
        };
        let biome_names = source.names();
        let rule = s.material_rule.clone().ok_or_else(|| Error::Missing("material_rule".into()))?;
        let material = MaterialSystem::new(pack, &mut g, &mut blocks, &rule, &biome_names, gc, default_block)?;
        let mut carvers = Vec::new();
        let mut carver_ids: HashMap<String, u16> = HashMap::new();
        let mut biome_carvers = Vec::with_capacity(biome_names.len());
        for name in &biome_names {
            let mut list = Vec::new();
            if let Ok(j) = pack.json("biome", name) {
                let ids: Vec<String> = match j.get("carvers") {
                    Some(Json::Str(s)) => vec![s.clone()],
                    Some(Json::Arr(a)) => a.iter().filter_map(Json::as_str).map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                for id in ids {
                    if id.starts_with('#') {
                        return Err(Error::Format(format!("unhandled cave tag: {id}")));
                    }
                    let id = full_id(&id);
                    let k = match carver_ids.get(&id) {
                        Some(k) => *k,
                        None => {
                            carvers.push(Carver::load(pack, &id, &gc)?);
                            let k = (carvers.len() - 1) as u16;
                            carver_ids.insert(id, k);
                            k
                        }
                    };
                    list.push(k);
                }
            }
            biome_carvers.push(list);
        }
        // The contribution of the structures can only be added afterwards if the final density is
        // `x + beardifier` at the top.
        let mut top = g.settings.router[7].clone();
        while let Df::Ref(id) = &*top {
            match g.defs().function(id) {
                Some(f) => top = f,
                None => break,
            }
        }
        let beard_ok = matches!(&*top, Df::Binary(Binary::Add, _, r) if **r == Df::Simple(Simple::Beardifier));
        let lazy_step = g.program.nodes.iter().fold(8i64, |l, n| match n {
            crate::sampler::S::Interpolated { cell: [_, cy, _], .. } => {
                let (mut a, mut b) = (l, i64::from(*cy));
                while b != 0 {
                    (a, b) = (b, a % b);
                }
                l / a * i64::from(*cy)
            }
            _ => l,
        });
        let lazy_step = i32::try_from(lazy_step).unwrap_or(i32::MAX);
        let ids = TerrainIds::resolve(&blocks);
        let ranks = biome_carvers.iter().map(Vec::len).max().unwrap_or(0) + 1;
        let cave_rank_seeds = (0..ranks as i64).map(|k| LargeFeatureSeed::new(seed, k)).collect();
        Ok(TerrainGenerator {
            cave_rank_seeds,
            opts: TerrainOpts::from_env(),
            ids,
            lazy_step,
            lazy_cells: 1,
            lazy_mode: 3,
            baseh: BaseHeightMemo::default(),
            replay: crate::carver::ReplayCache::default(),
            zoom_seed: crate::rng::biome_zoom_seed(seed),
            picker: FluidPicker::new(s.sea_level, default_fluid, lava),
            g,
            blocks,
            source,
            biome_names,
            world_min_y,
            world_height,
            gc,
            aquifer,
            surface_levels_shareable,
            surface_climate_caches,
            material,
            carvers,
            biome_carvers,
            default_block,
            beard_ok,
            flat: None,
            protect_top: 7,
        })
    }

    /// Generator of the regeneration below y = 0 of an old converted chunk: generation height
    /// −64..−1 (noise, surface, aquifers, caves bounded to the band, no protection at
    /// the top), same settings and same seed.
    pub fn retro(pack: &DataPack, settings_id: &str, source: BiomeSource, seed: i64) -> Result<Self, Error> {
        let (lo, hi) = crate::decor_region::RETRO_BAND;
        let mut t = Self::with_blending(pack, settings_id, source, seed, (lo, hi - lo), true)?;
        t.protect_top = 0;
        Ok(t)
    }

    /// Generator seen by the structures of a flat world: single biome, given layers (from bottom
    /// to top), generator starting at y 0 over 384 depth, sea at −63 (fixed values of the
    /// game for this generator). The noise is never sampled (settings of the main world
    /// kept only for the seed).
    pub fn flat(
        pack: &DataPack,
        layers: &[String],
        biome: &str,
        seed: i64,
        world_min_y: i32,
        world_height: i32,
    ) -> Result<Self, Error> {
        let mut t = Self::new(
            pack,
            "minecraft:overworld",
            BiomeSource::Fixed(full_id(biome)),
            seed,
            world_min_y,
            world_height,
        )?;
        let col: Vec<BlockId> = layers.iter().take(world_height as usize).map(|l| t.blocks.intern(l)).collect();
        t.gc = GenContext { min_y: world_min_y.max(0), depth: world_height.min(384), sea: -63 };
        t.g.settings.min_y = 0;
        t.g.settings.sea_level = -63;
        t.flat = Some(col);
        t.ids = TerrainIds::resolve(&t.blocks);
        Ok(t)
    }

    pub fn seed(&self) -> i64 {
        self.g.seed
    }

    /// Height context (generator bottom and depth bounded to the world, sea).
    pub fn gen_ctx(&self) -> crate::decor_pred::GenCtx {
        crate::decor_pred::GenCtx { min_y: self.gc.min_y, depth: self.gc.depth, sea_level: self.gc.sea }
    }

    /// Biomes of a chunk over the world height (step `biomes`).
    pub fn chunk_biomes(&self, cx: i32, cz: i32) -> ChunkBiomes {
        self.source.chunk_range(&self.g, cx, cz, self.world_min_y, self.world_height, &mut Searcher::default())
    }

    /// [`Self::chunk_biomes`] of a batch: where a surface tile prepared by an earlier batch holds
    /// the 2D climate of the chunk, the biomes read it instead of computing it (same values).
    fn chunk_biomes_of_batch(&self, cx: i32, cz: i32, climate: Option<&SurfaceLevelTiles>) -> ChunkBiomes {
        let mut ctx = Ctx::cached();
        if let Some(tiles) = climate {
            tiles.preload_chunk_climate(&mut ctx, cx, cz);
        }
        let s = &mut Searcher::default();
        self.source.chunk_range_in(&self.g, &mut ctx, cx, cz, self.world_min_y, self.world_height, s)
    }

    /// Biome of a source chunk for its caves: quart (min_x, 0, min_z), source without cache.
    pub fn carver_biome(&self, cx: i32, cz: i32) -> u16 {
        self.source.biome_at(&self.g, &mut Ctx::uncached(), &mut Searcher::default(), cx * 4, 0, cz * 4)
    }

    /// Fills the cache with what the terrain of `targets` reads: biomes, and the surface tiles of
    /// the aquifers (in parallel, without recomputation).
    pub fn prepare_biomes(&self, cache: &mut BiomeCache, targets: &[(i32, i32)]) {
        let need_tiles = self.missing_surface_tiles(cache, targets);
        if self.opts.batch_biome_tile {
            if self.prepare_biomes_on_tile(cache, targets, &need_tiles) {
                return;
            }
            // A batch too spread out: the tile of an earlier batch is let go.
            cache.carver_tile = SourceBiomeTile::default();
        }
        self.prepare_biomes_by_hashing(cache, targets, &need_tiles);
    }

    /// Can the aquifers of neighbouring chunks share their preliminary surface levels? (The
    /// level of a quart then depends on nothing but its position; false without noise aquifers.)
    pub fn surface_levels_shareable(&self) -> bool {
        self.surface_levels_shareable
    }

    /// Caches whose values over a surface tile are kept with it (`shared_climate_tiles`).
    #[doc(hidden)]
    pub fn surface_climate_caches(&self) -> &[u32] {
        &self.surface_climate_caches
    }

    /// Test hook: the generator behaves as if the surface levels could not be shared (every
    /// aquifer computes its own window, whatever the tiles hold).
    #[doc(hidden)]
    pub fn forbid_shared_surface_levels(&mut self) {
        self.surface_levels_shareable = false;
    }

    /// Surface tiles the aquifers of `targets` read and the cache lacks; none when the levels are
    /// not shared, or when the batch is too small for the tiles it would add.
    fn missing_surface_tiles(&self, cache: &BiomeCache, targets: &[(i32, i32)]) -> Vec<(i32, i32)> {
        if self.shared_surface_levels(cache).is_none() {
            return Vec::new();
        }
        let missing = cache.surface_tiles.missing_for(targets);
        if missing.len() > MOST_NEW_SURFACE_TILES_PER_TARGET * targets.len() {
            // The aquifers of this batch compute their own windows (and still read the tiles held).
            return Vec::new();
        }
        missing
    }

    /// Tiles the aquifers copy their surface levels from, `None` when each computes its own.
    fn shared_surface_levels<'a>(&self, cache: &'a BiomeCache) -> Option<&'a SurfaceLevelTiles> {
        (self.opts.aquifer_surface_tiles && self.surface_levels_shareable).then_some(&cache.surface_tiles)
    }

    /// Tiles whose kept climate the biomes of a batch read, `None` when the climate is not shared.
    fn shared_climate<'a>(&self, cache: &'a BiomeCache) -> Option<&'a SurfaceLevelTiles> {
        self.shared_surface_levels(cache).filter(|_| self.opts.shared_climate_tiles)
    }

    /// [`Self::prepare_biomes`] with the sources and chunks the targets need marked on the
    /// batch's rectangle: the cache maps are read once per position, not once per target and
    /// position (17 × 17 + 3 × 3 each), and the cave biomes stay in a dense tile that the cave
    /// masks read by index. `false` (nothing done) when the batch is too spread out.
    fn prepare_biomes_on_tile(
        &self,
        cache: &mut BiomeCache,
        targets: &[(i32, i32)],
        need_tiles: &[(i32, i32)],
    ) -> bool {
        let Some(rect) = ChunkRect::around(targets, CAVE_SOURCE_REACH) else { return false };
        if rect.area() > TILE_AREA_PER_TARGET * targets.len() {
            return false;
        }
        let side = 2 * CAVE_SOURCE_REACH as usize + 1;
        let (mut wants_source, mut wants_chunk) = (vec![false; rect.area()], vec![false; rect.area()]);
        let row_start = |x: i32, z: i32| rect.index(x, z).expect("inside the batch rectangle");
        for &(cx, cz) in targets {
            for dz in -CAVE_SOURCE_REACH..=CAVE_SOURCE_REACH {
                let i = row_start(cx - CAVE_SOURCE_REACH, cz + dz);
                wants_source[i..i + side].fill(true);
            }
            for dz in -1..=1 {
                let i = row_start(cx - 1, cz + dz);
                wants_chunk[i..i + 3].fill(true);
            }
        }
        let mut tile = SourceBiomeTile { rect, biomes: vec![SourceBiomeTile::UNKNOWN; rect.area()] };
        let (mut need_c, mut need_k) = (Vec::new(), Vec::new());
        for i in 0..rect.area() {
            let p = rect.position(i);
            if wants_chunk[i] && !cache.chunks.contains_key(&p) {
                need_c.push(p);
            }
            if wants_source[i] {
                match cache.carver.get(&p) {
                    Some(&b) => tile.biomes[i] = b,
                    None => need_k.push(p),
                }
            }
        }
        let computed = self.compute_batch_preparation(cache, &need_c, &need_k, need_tiles);
        for &((x, z), b) in &computed.source_biomes {
            tile.biomes[row_start(x, z)] = b;
        }
        cache.carver_tile = tile;
        Self::keep_batch_preparation(cache, computed);
        true
    }

    /// Adds what a batch computed to the cache.
    fn keep_batch_preparation(cache: &mut BiomeCache, computed: BatchPreparation) {
        cache.chunks.extend(computed.chunk_biomes);
        cache.carver.extend(computed.source_biomes);
        cache.surface_tiles.extend(computed.surface_tiles);
    }

    /// Surface tile of the aquifers at the tile position `at` (only asked for with noise aquifers).
    fn surface_tile(&self, at: (i32, i32)) -> SurfaceLevelTile {
        let aquifer = self.aquifer.as_ref().expect("surface tiles are only shared with noise aquifers");
        let climate_caches: &[u32] = if self.opts.shared_climate_tiles { &self.surface_climate_caches } else { &[] };
        SurfaceLevelTile::compute(&self.g, aquifer, at, climate_caches)
    }

    /// Biomes of the chunks `need_c`, cave biomes of the sources `need_k` and surface tiles
    /// `need_tiles`, in parallel. With `merged_biome_phase` every kind goes through one parallel
    /// pass (one wait for all the threads instead of one per kind), the long jobs first: the
    /// surface tiles, then the chunk biomes. `held`: the cache before the batch; the biomes of a
    /// chunk read the climate of the surface tile an earlier batch left there (the tiles of this
    /// batch are computed side by side with its biomes, never waited for).
    fn compute_batch_preparation(
        &self,
        held: &BiomeCache,
        need_c: &[(i32, i32)],
        need_k: &[(i32, i32)],
        need_tiles: &[(i32, i32)],
    ) -> BatchPreparation {
        let climate = self.shared_climate(held);
        let biomes_of_chunk = |x: i32, z: i32| self.chunk_biomes_of_batch(x, z, climate);
        if !self.opts.merged_biome_phase {
            return BatchPreparation {
                surface_tiles: need_tiles.par_iter().map(|&at| (at, self.surface_tile(at))).collect(),
                chunk_biomes: need_c.par_iter().map(|&(x, z)| ((x, z), biomes_of_chunk(x, z))).collect(),
                source_biomes: need_k.par_iter().map(|&(x, z)| ((x, z), self.carver_biome(x, z))).collect(),
            };
        }
        enum Computed {
            Tile((i32, i32), SurfaceLevelTile),
            Chunk((i32, i32), ChunkBiomes),
            Source((i32, i32), u16),
        }
        let (tiles_end, chunks_end) = (need_tiles.len(), need_tiles.len() + need_c.len());
        let all: Vec<Computed> = (0..chunks_end + need_k.len())
            .into_par_iter()
            .map(|i| {
                if i < tiles_end {
                    Computed::Tile(need_tiles[i], self.surface_tile(need_tiles[i]))
                } else if i < chunks_end {
                    let (x, z) = need_c[i - tiles_end];
                    Computed::Chunk((x, z), biomes_of_chunk(x, z))
                } else {
                    let (x, z) = need_k[i - chunks_end];
                    Computed::Source((x, z), self.carver_biome(x, z))
                }
            })
            .collect();
        let mut computed = BatchPreparation {
            chunk_biomes: Vec::with_capacity(need_c.len()),
            source_biomes: Vec::with_capacity(need_k.len()),
            surface_tiles: Vec::with_capacity(need_tiles.len()),
        };
        for done in all {
            match done {
                Computed::Tile(at, tile) => computed.surface_tiles.push((at, tile)),
                Computed::Chunk(p, b) => computed.chunk_biomes.push((p, b)),
                Computed::Source(p, b) => computed.source_biomes.push((p, b)),
            }
        }
        computed
    }

    /// [`Self::prepare_biomes`] through hash sets (old path, and batches too spread out).
    fn prepare_biomes_by_hashing(&self, cache: &mut BiomeCache, targets: &[(i32, i32)], need_tiles: &[(i32, i32)]) {
        let mut need_c: Vec<(i32, i32)> = Vec::new();
        let mut need_k: Vec<(i32, i32)> = Vec::new();
        let mut seen_c = hashbrown::HashSet::new();
        let mut seen_k = hashbrown::HashSet::new();
        for &(cx, cz) in targets {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let p = (cx + dx, cz + dz);
                    if !cache.chunks.contains_key(&p) && seen_c.insert(p) {
                        need_c.push(p);
                    }
                }
            }
            for dx in -8..=8 {
                for dz in -8..=8 {
                    let p = (cx + dx, cz + dz);
                    if !cache.carver.contains_key(&p) && seen_k.insert(p) {
                        need_k.push(p);
                    }
                }
            }
        }
        let computed = self.compute_batch_preparation(cache, &need_c, &need_k, need_tiles);
        Self::keep_batch_preparation(cache, computed);
    }

    /// Filling volume of the chunk (noise height bounded to the world), `None` if it is empty.
    pub fn fill_volume(&self, cx: i32, cz: i32) -> Option<Volume> {
        let s = &self.g.settings;
        let min_y = s.min_y.max(self.world_min_y);
        let h = (s.min_y + s.height).min(self.world_min_y + self.world_height) - min_y;
        (h > 0).then(|| Volume::new(16, h, 16, cx * 16, min_y, cz * 16))
    }

    /// Terrain of a chunk (end of the `terrain` step, before decoration). The biomes missing from the
    /// cache are computed on the fly.
    pub fn generate(
        &self,
        cx: i32,
        cz: i32,
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
    ) -> ProtoTerrain {
        self.generate_until(cx, cz, cache, structures, Stage::Carvers)
    }

    /// Like [`Self::generate`], stopped after the sub-step `stop` (verification, debugging).
    pub fn generate_until(
        &self,
        cx: i32,
        cz: i32,
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
        stop: Stage,
    ) -> ProtoTerrain {
        self.generate_within((cx, cz), cache, structures, None, stop)
    }

    /// Terrain of a chunk that blends into the old terrain `blend` (generator made for it, see
    /// [`Self::with_blending`]). `cache` holds the biomes of the 3 × 3 chunks as they really are.
    pub fn generate_blended(
        &self,
        at: (i32, i32),
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
        blend: Option<Arc<Blend>>,
    ) -> ProtoTerrain {
        self.generate_within(at, cache, structures, blend, Stage::Carvers)
    }

    fn generate_within(
        &self,
        (cx, cz): (i32, i32),
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
        blend: Option<Arc<Blend>>,
        stop: Stage,
    ) -> ProtoTerrain {
        // A buffer is only handed back when the conversion reuses them (`DimGen::terrain`).
        let mut chunk = ProtoTerrain::with_spare_blocks(cx, cz, self.world_min_y, self.world_height);
        let Some(vol) = self.fill_volume(cx, cz) else { return chunk };
        with_eval_context(|ctx| {
            ctx.blend = blend;
            self.run_stages(&mut chunk, ctx, vol, cache, structures, stop);
        });
        chunk
    }

    /// Sub-steps of `terrain` on the chunk up to `stop`, in the context `ctx`.
    fn run_stages(
        &self,
        chunk: &mut ProtoTerrain,
        ctx: &mut Ctx,
        vol: Volume,
        cache: &BiomeCache,
        structures: Option<&dyn StructureDensity>,
        stop: Stage,
    ) {
        let mut aquifer = self.new_chunk_aquifer(ctx, &vol, cache);
        let mut density = self.g.volume(self.g.router.final_density, ctx, &vol);
        if let Some(s) = structures {
            assert!(self.beard_ok, "final density without beardifier term at the top");
            s.add_to_volume(&mut density, &vol);
        }
        self.fill(chunk, &mut aquifer, ctx, &density, &vol);
        if stop == Stage::Fill {
            return;
        }
        self.surface(chunk, ctx, vol, cache);
        if stop == Stage::Surface {
            return;
        }
        self.carve(chunk, &mut aquifer, ctx, cache);
    }

    /// `surface` sub-step: surface rules over the filled chunk.
    fn surface(&self, chunk: &mut ProtoTerrain, ctx: &mut Ctx, vol: Volume, cache: &BiomeCache) {
        let (cx, cz) = (chunk.cx, chunk.cz);
        let owned: Vec<ChunkBiomes>;
        let mut refs: Vec<&ChunkBiomes> = Vec::with_capacity(9);
        let missing = (-1..=1).any(|dx| (-1..=1).any(|dz| !cache.chunks.contains_key(&(cx + dx, cz + dz))));
        if missing {
            owned = (-1..=1)
                .flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)))
                .map(|(dx, dz)| self.chunk_biomes(cx + dx, cz + dz))
                .collect();
            refs.extend(owned.iter());
        } else {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    refs.push(&cache.chunks[&(cx + dx, cz + dz)]);
                }
            }
        }
        let possible = possible_biomes(self.biome_names.len(), &refs);
        let chunks: [&ChunkBiomes; 9] = std::array::from_fn(|i| refs[i]);
        let mut view = BiomeView::Region {
            chunks,
            cx,
            cz,
            zoom_seed: self.zoom_seed,
            min_qy: self.world_min_y >> 2,
            // The whole column, also under the part below 0 of an old chunk made alone.
            max_qy: (self.world_min_y >> 2) + chunks[0].height_q - 1,
        };
        let mut env = Env { g: &self.g, ctx, biomes: &mut view };
        self.material.build_surface(chunk, &self.blocks, &mut env, vol, Some(&possible));
    }

    /// "Base" column at (x, z): filling by the noise alone (density, aquifers), without
    /// surface or caves, from top to bottom; `stop` stops at the first block that satisfies it.
    /// Returns the blocks of the top of the generator up to the stop (index 0 = the highest) and the y of the
    /// highest block read.
    fn noise_column(&self, x: i32, z: i32, lazy: bool, stop: impl Fn(BlockId) -> bool) -> (Vec<BlockId>, i32) {
        let s = &self.g.settings;
        let min_y = s.min_y.max(self.world_min_y);
        let top = (s.min_y + s.height).min(self.world_min_y + self.world_height);
        let h = top - min_y;
        if h <= 0 {
            return (Vec::new(), top - 1);
        }
        let vol = Volume::new(1, h, 1, x, min_y, z);
        let blocks = with_eval_context(|ctx| {
            // A lone column has no batch behind it: its aquifer computes its own surface levels.
            let mut aquifer = self.new_aquifer(ctx, &vol);
            // Adaptive probe (mode 3): attempted as long as it finds the block often enough.
            let adaptive = self.lazy_mode == 3;
            if lazy && (!adaptive || self.baseh.probe_worth()) {
                self.lazy_noise_column(ctx, &mut aquifer, &vol, &stop)
            } else {
                let mut out = Vec::with_capacity(h as usize);
                self.column_blocks_until(ctx, &mut aquifer, &vol, &stop, &mut out);
                out
            }
        });
        (blocks, top - 1)
    }

    /// Base column `vol` (1 × height × 1) by slices aligned on the interpolation cells, from top
    /// to bottom: each block gets the same density as in the full volume.
    /// Splitting (`lazy_mode`): 0 = fixed slices of `lazy_cells` cells; 1 = slices
    /// that double; 2 = a probe of `lazy_cells` cells then the rest at once; 3 = like 2,
    /// probe abandoned when it succeeds less than one time in 4 (after 64 attempts).
    fn lazy_noise_column(
        &self,
        ctx: &mut Ctx,
        aquifer: &mut Aquifer,
        vol: &Volume,
        stop: &impl Fn(BlockId) -> bool,
    ) -> Vec<BlockId> {
        let (min_y, top) = (vol.y0, vol.y0 + vol.sy);
        let adaptive = self.lazy_mode == 3;
        let mut seg = self.lazy_step.saturating_mul(self.lazy_cells.max(1));
        let mut out = Vec::new();
        let mut hi = top;
        let mut first = true;
        while hi > min_y {
            let lo = self.lazy_bottom(hi, min_y, &mut seg, first);
            let probing = first;
            first = false;
            let slice = Volume::new(1, hi - lo, 1, vol.x0, lo, vol.z0);
            let found = self.column_blocks_until(ctx, aquifer, &slice, stop, &mut out);
            if adaptive && probing {
                self.baseh.probe(found);
            }
            if found {
                break;
            }
            hi = lo;
        }
        out
    }

    /// Blocks of the column `vol` (1 × height × 1) from top to bottom, pushed onto `out` up to the
    /// first one that satisfies `stop` (included). Returns whether one did.
    fn column_blocks_until(
        &self,
        ctx: &mut Ctx,
        aquifer: &mut Aquifer,
        vol: &Volume,
        stop: &impl Fn(BlockId) -> bool,
        out: &mut Vec<BlockId>,
    ) -> bool {
        let density = self.g.volume(self.g.router.final_density, ctx, vol);
        let (x, z) = (vol.x0, vol.z0);
        (0..vol.sy).rev().any(|iy| {
            let y = vol.y0 + iy;
            let (b, _) = aquifer.compute(&self.g, ctx, x, y, z, f64::from(density[iy as usize]));
            let b = b.unwrap_or(self.default_block);
            out.push(b);
            stop(b)
        })
    }

    /// Bottom of the next slice (`hi` excluded) of the lazy base height: aligned on the
    /// interpolation cells, bounded to the generator bottom.
    fn lazy_bottom(&self, hi: i32, min_y: i32, seg: &mut i32, first: bool) -> i32 {
        if !first && self.lazy_mode == 1 {
            *seg = seg.saturating_mul(2);
        }
        if !first && self.lazy_mode >= 2 {
            return min_y;
        }
        let step = self.lazy_step;
        hi.saturating_sub(*seg).div_euclid(step).saturating_mul(step).max(min_y)
    }

    /// Slice check: final density of the column (x, z) assembled slice by
    /// slice like the lazy base height, and the same through the full volume.
    #[doc(hidden)]
    pub fn lazy_density_check(&self, x: i32, z: i32) -> (Vec<f32>, Vec<f32>) {
        let s = &self.g.settings;
        let min_y = s.min_y.max(self.world_min_y);
        let top = (s.min_y + s.height).min(self.world_min_y + self.world_height);
        if top <= min_y {
            return (Vec::new(), Vec::new());
        }
        let mut ctx = Ctx::cached();
        let full = self.g.volume(self.g.router.final_density, &mut ctx, &Volume::new(1, top - min_y, 1, x, min_y, z));
        let mut ctx = Ctx::cached();
        let mut parts = Vec::new();
        let mut seg = self.lazy_step.saturating_mul(self.lazy_cells.max(1));
        let (mut hi, mut first) = (top, true);
        while hi > min_y {
            let lo = self.lazy_bottom(hi, min_y, &mut seg, first);
            first = false;
            parts.push(self.g.volume(self.g.router.final_density, &mut ctx, &Volume::new(1, hi - lo, 1, x, lo, z)));
            hi = lo;
        }
        (parts.into_iter().rev().flatten().collect(), full)
    }

    /// "Base" height (first free y) of a column without decoration or surface: non-air
    /// (`WORLD_SURFACE_WG`) or blocking movement (`OCEAN_FLOOR_WG`); world bottom if nothing.
    pub fn base_height(&self, x: i32, z: i32, ocean_floor: bool) -> i32 {
        let b = &self.blocks;
        let pred = |id: BlockId| if ocean_floor { b.blocks_motion(id) } else { !b.is_air(id) };
        if let Some(layers) = &self.flat {
            return match layers.iter().rposition(|&id| pred(id)) {
                Some(i) => self.world_min_y + i as i32 + 1,
                None => self.world_min_y,
            };
        }
        use std::sync::atomic::Ordering::Relaxed;
        self.baseh.calls.fetch_add(1, Relaxed);
        let key = (x, z, ocean_floor);
        let shard = &self.baseh.shards[(x.wrapping_mul(31).wrapping_add(z) & 15) as usize];
        if self.opts.baseh_memo
            && let Some(&h) = shard.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key)
        {
            self.baseh.hits.fetch_add(1, Relaxed);
            return h;
        }
        let (col, top) = self.noise_column(x, z, self.opts.baseh_lazy, pred);
        let h = match col.last() {
            Some(&id) if pred(id) => top - (col.len() as i32 - 1) + 1,
            _ => self.world_min_y,
        };
        if self.opts.baseh_memo {
            let mut m = shard.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if m.len() >= BASEH_MEMO_CAP {
                m.clear();
            }
            m.insert(key, h);
        }
        h
    }

    /// Bytes and number of cave carvings kept for the replay.
    pub fn carver_replay_usage(&self) -> (usize, usize) {
        self.replay.usage()
    }

    /// Calls to [`Self::base_height`] (noise world) and answers served by the memo.
    pub fn base_height_stats(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.baseh.calls.load(Relaxed), self.baseh.hits.load(Relaxed))
    }

    /// Identifiers (lava, water) given to the aquifers.
    fn fluid_ids(&self) -> (BlockId, BlockId) {
        if self.opts.ids {
            (self.ids.lava, self.ids.water)
        } else {
            (self.blocks.get("minecraft:lava").unwrap_or(AIR), self.blocks.get("minecraft:water").unwrap_or(AIR))
        }
    }

    /// Aquifer of the volume `v` of this generator, computing its own surface levels.
    pub fn new_aquifer(&self, ctx: &mut Ctx, v: &Volume) -> Aquifer {
        Aquifer::new(&self.g, ctx, self.aquifer, self.picker, self.fluid_ids(), v, None)
    }

    /// Aquifer of the chunk volume `v`, as the terrain of the chunk creates it: its surface levels
    /// come from the tiles of `cache` where the batch prepared them (`aquifer_surface_tiles`).
    pub fn new_chunk_aquifer(&self, ctx: &mut Ctx, v: &Volume, cache: &BiomeCache) -> Aquifer {
        let shared_surface = self.shared_surface_levels(cache);
        Aquifer::new(&self.g, ctx, self.aquifer, self.picker, self.fluid_ids(), v, shared_surface)
    }

    /// Whole base column (from world bottom to top), air outside the generator.
    pub fn base_column(&self, x: i32, z: i32) -> Vec<BlockId> {
        let mut out = vec![AIR; self.world_height as usize];
        if let Some(layers) = &self.flat {
            out[..layers.len()].copy_from_slice(layers);
            return out;
        }
        let (col, top) = self.noise_column(x, z, false, |_| false);
        for (i, &id) in col.iter().enumerate() {
            let y = top - i as i32;
            if let Some(o) = out.get_mut((y - self.world_min_y) as usize) {
                *o = id;
            }
        }
        out
    }

    /// Terrain of several chunks in parallel (biomes prepared first).
    pub fn generate_many(&self, targets: &[(i32, i32)]) -> Vec<ProtoTerrain> {
        let mut cache = BiomeCache::default();
        self.prepare_biomes(&mut cache, targets);
        targets.par_iter().map(|&(cx, cz)| self.generate(cx, cz, &cache, None)).collect()
    }

    /// `fill` sub-step: every cell of the fresh chunk `chunk` inside `vol` gets the block of its
    /// density and of the aquifers, column by column, from the top down.
    fn fill(&self, chunk: &mut ProtoTerrain, aquifer: &mut Aquifer, ctx: &mut Ctx, density: &[f32], vol: &Volume) {
        if self.opts.fill_column_tracking {
            self.fill_tracking_columns(chunk, aquifer, ctx, density, vol);
        } else {
            self.fill_block_by_block(chunk, aquifer, ctx, density, vol);
        }
    }

    /// Block of the filling at (bx, by, bz) of density `d`, and whether its fluid is marked for
    /// post-processing; `None` = the default block.
    #[inline]
    fn fill_block(
        &self,
        aquifer: &mut Aquifer,
        ctx: &mut Ctx,
        bx: i32,
        by: i32,
        bz: i32,
        d: f32,
    ) -> (Option<BlockId>, bool) {
        let o = self.opts;
        if o.aq_pretest && d > 0.0 {
            (None, false)
        } else if o.aq_colwin {
            aquifer.compute_column(&self.g, ctx, bx, by, bz, f64::from(d), o.aq_net)
        } else {
            aquifer.compute(&self.g, ctx, bx, by, bz, f64::from(d))
        }
    }

    /// Filling that knows the chunk is fresh (`fill_column_tracking`): a cell is written once, so
    /// the old block need not be read back nor its counts undone; and walking a column from the
    /// top down, the first block that counts for a generation map is the map's height, so both
    /// maps are written once at the end of the column instead of being updated per block.
    fn fill_tracking_columns(
        &self,
        chunk: &mut ProtoTerrain,
        aquifer: &mut Aquifer,
        ctx: &mut Ctx,
        density: &[f32],
        vol: &Volume,
    ) {
        let b = &self.blocks;
        // Most cells hold the default block: its facts are read once per chunk.
        let default = (self.default_block, FillFacts::of(b, self.default_block));
        // Counts kept apart from the chunk while its blocks are written (no aliasing to re-check).
        let mut section_counts = std::mem::take(&mut chunk.section_counts);
        for z in 0..vol.sz {
            let bz = vol.bz(z);
            for x in 0..vol.sx {
                let bx = vol.bx(x);
                let base = vol.index(x, 0, z);
                let mut column = ColumnTops::default();
                for y in (0..vol.sy).rev() {
                    let by = vol.by(y);
                    let (s, update) = self.fill_block(aquifer, ctx, bx, by, bz, density[base + y as usize]);
                    let (s, facts) = s.map_or(default, |s| (s, FillFacts::of(b, s)));
                    if s == AIR {
                        continue;
                    }
                    chunk.set_fresh(x, by, z, s);
                    if facts.not_air {
                        section_counts[chunk.section_index(by)] += 1;
                    }
                    column.record(by, facts);
                    if update && facts.has_fluid {
                        chunk.mark_post_processing(x, by, z);
                    }
                }
                chunk.set_generation_heights(x, z, column.highest_blocking_motion, column.highest_not_air);
            }
        }
        chunk.section_counts = section_counts;
    }

    /// Filling through the general placement (old path): each block reads the old one back and
    /// updates both generation maps.
    fn fill_block_by_block(
        &self,
        chunk: &mut ProtoTerrain,
        aquifer: &mut Aquifer,
        ctx: &mut Ctx,
        density: &[f32],
        vol: &Volume,
    ) {
        let b = &self.blocks;
        for z in 0..vol.sz {
            let bz = vol.bz(z);
            for x in 0..vol.sx {
                let bx = vol.bx(x);
                let base = vol.index(x, 0, z);
                for y in (0..vol.sy).rev() {
                    let by = vol.by(y);
                    let (s, update) = self.fill_block(aquifer, ctx, bx, by, bz, density[base + y as usize]);
                    let s = s.unwrap_or(self.default_block);
                    if s != AIR {
                        chunk.set_raw(b, x, by, z, s);
                        chunk.update_heightmaps(b, x, by, z, s);
                        if update && b.has_fluid(s) {
                            chunk.mark_post_processing(x, by, z);
                        }
                    }
                }
            }
        }
    }

    /// Carved-cave mask of the chunk (cx, cz): carvings of the 17 × 17 neighbouring sources.
    pub fn carving_mask(&self, cx: i32, cz: i32, cache: &BiomeCache) -> CarvingMask {
        self.carving_mask_sabotaged(cx, cz, cache, CarvingSabotage::None)
    }

    /// [`Self::carving_mask`] with a deliberate error of an optimised path (tests that must see it).
    #[doc(hidden)]
    pub fn carving_mask_sabotaged(&self, cx: i32, cz: i32, cache: &BiomeCache, sabotage: CarvingSabotage) -> CarvingMask {
        let gc = self.gc;
        // A world may end below the height of its generator: nothing above the world is written, and
        // the aquifer has no cells there. (Not cut at the top of the noise: in a world that goes
        // higher, the game carves above it.)
        let world_top = self.world_min_y + self.world_height - 1;
        let max_y = (gc.min_y + gc.depth - 1 - self.protect_top).min(world_top);
        let mut mask = CarvingMask::new(gc.min_y + 1, max_y);
        {
            let o = self.opts;
            let mut t = Target::new(cx * 16, cz * 16, &mut mask, o.carver_yd, o.carver_widths);
            t.reach_box = o.carver_reach_box;
            t.sabotage = sabotage;
            let pretest_rank_shift = usize::from(sabotage == CarvingSabotage::PretestNextRank);
            for dx in -8..=8 {
                for dz in -8..=8 {
                    let (sx, sz) = (cx + dx, cz + dz);
                    let biome = self.source_cave_biome(cache, sx, sz);
                    let Some(list) = self.biome_carvers.get(biome as usize) else { continue };
                    for (k, &ci) in list.iter().enumerate() {
                        let carver = &self.carvers[ci as usize];
                        if !o.carver_replay {
                            let mut r = large_feature_random(self.g.seed, k as i64, sx, sz);
                            carver.run(&gc, &mut r, sx, sz, &mut t);
                            continue;
                        }
                        // About 9 sources in 10 fail their starting draw and carve nothing: redoing
                        // that draw costs far less than the cache's lock, hashing and shared pointer.
                        let rank = &self.cave_rank_seeds[k + pretest_rank_shift];
                        if o.carver_start_pretest && !carver.starts(rank, sx, sz) {
                            continue;
                        }
                        let rec = self.replay.get((ci, k as u16, sx, sz), || {
                            carver.record(&gc, &mut large_feature_random(self.g.seed, k as i64, sx, sz), sx, sz)
                        });
                        if rec.may_reach(&t) {
                            rec.replay(&mut t);
                        }
                    }
                }
            }
        }
        mask
    }

    /// Cave biome of the source chunk (sx, sz): from the batch tile, else the cache, else computed.
    fn source_cave_biome(&self, cache: &BiomeCache, sx: i32, sz: i32) -> u16 {
        if self.opts.batch_biome_tile
            && let Some(b) = cache.carver_tile.get(sx, sz)
        {
            return b;
        }
        cache.carver.get(&(sx, sz)).copied().unwrap_or_else(|| self.carver_biome(sx, sz))
    }

    /// Biomes seen by the top material of the caves: the source itself, or with
    /// `cave_top_from_chunk_biomes` the biomes of the 3 × 3 chunks around when the cache holds
    /// them all (the source answers outside them).
    fn cave_top_view<'a>(&'a self, cache: &'a BiomeCache, cx: i32, cz: i32) -> BiomeView<'a> {
        let source = BiomeView::Source { src: &self.source, zoom_seed: self.zoom_seed, searcher: Searcher::default() };
        if !self.opts.cave_top_from_chunk_biomes || cache.as_they_are {
            return source;
        }
        // Same order as the surface step: x major, z minor.
        let around: [Option<&ChunkBiomes>; 9] =
            std::array::from_fn(|i| cache.chunks.get(&(cx + i as i32 / 3 - 1, cz + i as i32 % 3 - 1)));
        if around.iter().any(Option::is_none) {
            return source;
        }
        BiomeView::ChunkThenSource {
            chunks: around.map(|c| c.expect("all nine checked above")),
            cx,
            cz,
            zoom_seed: self.zoom_seed,
            min_qy: self.world_min_y >> 2,
            max_qy: (self.world_min_y >> 2) + (self.world_height >> 2) - 1,
            src: &self.source,
            searcher: Searcher::default(),
        }
    }

    fn carve(&self, chunk: &mut ProtoTerrain, aquifer: &mut Aquifer, ctx: &mut Ctx, cache: &BiomeCache) {
        let mask = self.carving_mask(chunk.cx, chunk.cz, cache);
        if mask.is_empty() {
            return;
        }
        let b = &self.blocks;
        let (dirt, grass, mycelium) = if self.opts.ids {
            (self.ids.dirt, self.ids.grass, self.ids.mycelium)
        } else {
            (b.get("minecraft:dirt"), b.get("minecraft:grass_block"), b.get("minecraft:mycelium"))
        };
        let mut view = self.cave_top_view(cache, chunk.cx, chunk.cz);
        let blend = ctx.blend.clone();
        let (bx0, bz0) = (chunk.min_x(), chunk.min_z());
        mask.visit_with(self.opts.carving_mask_read_by_runs, |x, z, bottom, top| {
            let mut has_grass = false;
            let (wx, wz) = (bx0 + x, bz0 + z);
            let mut y = top;
            while y >= bottom {
                let old = chunk.get(x, y, z);
                if !b.uncarvable(old) && blend.as_ref().is_none_or(|b| b.lets_carve(x, y, z)) {
                    if Some(old) == grass || Some(old) == mycelium {
                        has_grass = true;
                    }
                    let (s, update) = aquifer.compute(&self.g, ctx, wx, y, wz, 0.0);
                    if let Some(s) = s {
                        chunk.set(b, x, y, z, s);
                        if update && b.has_fluid(s) {
                            chunk.mark_post_processing(x, y, z);
                        }
                        if has_grass && dirt.is_some() && Some(chunk.get(x, y - 1, z)) == dirt {
                            let mut env = Env { g: &self.g, ctx, biomes: &mut view };
                            if let Some(top) = self.material.top_material(chunk, &mut env, x, y - 1, z, b.has_fluid(s))
                            {
                                chunk.set(b, x, y - 1, z, top);
                                if b.has_fluid(top) {
                                    chunk.mark_post_processing(x, y - 1, z);
                                }
                            }
                        }
                    }
                }
                y -= 1;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// World that ends below its noise (a data pack's dimension type over the stock noise
    /// settings): the caves reach up to the height of the generator, but nothing above the world is
    /// read nor written, and the aquifer of a chunk has no cells that high. Under hills the caves
    /// left above the top asked the aquifer for a cell outside its grid (panic). The caves are
    /// now those of the whole world cut at the top.
    #[test]
    fn caves_stop_at_the_top_of_a_world_lower_than_its_noise() {
        let Some(w) = crate::structure::tests::world_data() else { return };
        let generator = |min_y: i32| {
            let (source, settings) =
                BiomeSource::from_preset(&w.pack, "minecraft:normal", "minecraft:overworld").unwrap();
            TerrainGenerator::new(&w.pack, &settings, source, 1, min_y, 384).unwrap()
        };
        let (whole, low) = (generator(-64), generator(-256));
        let low_top = 127;
        assert_eq!((low.gc.min_y, low.gc.depth), (whole.gc.min_y, whole.gc.depth), "other caves drawn");
        // Hills of the seed 1.
        let targets: Vec<(i32, i32)> = (-210..-194).flat_map(|x| (-36..-28).map(move |z| (x, z))).collect();
        let mut cache = BiomeCache::default();
        low.prepare_biomes(&mut cache, &targets);
        let caves = |t: &TerrainGenerator, (cx, cz): (i32, i32)| {
            let mut runs = Vec::new();
            t.carving_mask(cx, cz, &cache).visit_with(true, |x, z, bottom, top| runs.push([x, z, bottom, top]));
            runs
        };
        let mut runs_above = 0;
        for &at in &targets {
            let mut cut = caves(&whole, at);
            runs_above += cut.iter().filter(|[.., top]| *top > low_top).count();
            cut.retain(|[_, _, bottom, _]| *bottom <= low_top);
            for [.., top] in &mut cut {
                *top = low_top.min(*top);
            }
            assert_eq!(caves(&low, at), cut, "caves of the chunk {at:?}");
        }
        assert!(runs_above > 0, "no cave above the low world: pointless test");
        assert_eq!(low.generate_many(&targets).len(), targets.len());
    }
}
