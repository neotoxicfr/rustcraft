//! Generation of missing chunks (`generation-decoration.md` § 1) on a dedicated thread, without blocking the
//! tick: statuses in the official order (terrain → 3×3 decoration → light → full).
//!
//! The thread owns the proto-chunks (status `terrain` or decorated): those on disk (written by the
//! game or by us) are reread, the others generated. To make a chunk C full: terrain of the
//! 5×5 around C, decoration of the 3×3 (each one's decoration writes into its neighbours), light
//! of C over its 3×3 area, then conversion. Modified proto-chunks go to the server as NBT
//! (written to disk the way the game does: when evicted from the table and at save, or at
//! every batch with `RUSTCRAFT_OPT_PROTO_LAZY=0`); a full chunk is returned to it to be sent and
//! saved. Parallel decoration by classes (cx mod 3, cz mod 3): two 3×3 regions of the same
//! class are disjoint, so the result only depends on the order of the classes.

use hashbrown::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use rayon::prelude::*;
use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use rc_world::LightLayer;

/// Redone light of a full chunk: (position, sky, blocks).
type Relit = ((i32, i32), Vec<LightLayer>, Vec<LightLayer>);
use rc_worldgen::chunkgen::{DimGen, FlatSpec, GenSpec, OldSurroundings, SourceSpec, TerrainReferences, WorldData};
use rc_worldgen::decor_region::{DecoChunk, OldStep};
use rc_worldgen::structure::DrawnStarts;
use rc_worldgen::terrain::BiomeCache;

use crate::chunk::{Chunk, Height};
use crate::generation_nbt::{Conv, DECORATED, RANK_FEATURES, RANK_FULL, RANK_TERRAIN, TERRAIN};
use crate::generation_timing::{BatchClock, BatchTiming, Phase, SetupClock, generation_log};
use crate::nbtio;
use crate::states::States;
use crate::world::Dimension;

#[path = "command_generators.rs"]
pub(crate) mod command_generators;
use command_generators::{BuiltGenerator, ReleaseOnExit, ThreadGenerator};

#[path = "generation_block_changes.rs"]
mod block_changes;
use block_changes::{BlockChange, ChangesForGenerator, ServerChanges};

#[path = "generation_mushroom_light.rs"]
mod mushroom_light;
use mushroom_light::LightZone;
pub(crate) use mushroom_light::MushroomLightCounts;

#[path = "generation_returned_chunks.rs"]
mod returned_chunks;
use returned_chunks::ReturnedChunks;

#[path = "old_chunks.rs"]
mod old_chunks;
use old_chunks::OldChunks;
pub(crate) use old_chunks::write_old_heights;

#[path = "generation_requests.rs"]
mod requests;
use requests::{Rank, RequestPaths, Requests};

/// Chunks targeted per batch (close to one another: taken by distance to the players).
const BATCH: usize = 24;
/// Proto-chunks kept in the table at most (≈ 400 KB each); the evicted ones whose write
/// is not yet acknowledged stay apart (`Parked`).
const KEEP: usize = 900;

#[cfg(test)]
thread_local! {
    /// Tests: cap of the generator map started from this thread (evictions exercised).
    pub(crate) static TEST_KEEP: std::cell::Cell<usize> = const { std::cell::Cell::new(KEEP) };
    /// Tests: lazy write of proto-chunks imposed on the generator started from this thread.
    pub(crate) static TEST_PROTO_LAZY: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// Tests: pause between the relights and the new chunks of each batch of the generator started
    /// from this thread (see `Worker::process`, step 4).
    pub(crate) static TEST_PAUSE_BETWEEN_LIGHT_AND_CHUNKS: std::cell::Cell<std::time::Duration> =
        const { std::cell::Cell::new(std::time::Duration::ZERO) };
    /// Tests: flush without waiting imposed on the saves made from this thread.
    pub(crate) static TEST_PROTO_FLUSH_ASYNC: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// Tests: end of the last flush a save requested without waiting for it (`flush_gen(false)`).
    pub(crate) static TEST_ASYNC_FLUSH_DONE: std::cell::RefCell<Option<Receiver<()>>> =
        const { std::cell::RefCell::new(None) };
}

/// `RUSTCRAFT_OPT_PROTO_LAZY` (default 1; `0`: all modified proto-chunks written at every
/// batch): a proto-chunk is only written when evicted from the table or at save; a proto
/// that became full in the meantime never is (the full one replaces it).
fn proto_lazy() -> bool {
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = opt_switch(&C, "RUSTCRAFT_OPT_PROTO_LAZY", true);
    #[cfg(test)]
    let on = TEST_PROTO_LAZY.with(std::cell::Cell::get).unwrap_or(on);
    on
}

/// `RUSTCRAFT_OPT_PROTO_FLUSH_ASYNC` (default 1; `0`: awaited): the automatic save and
/// the pause one request the pending proto-chunks without waiting for them (written right after
/// `level.dat`, at the next tick's pickup); closing always waits for them. Waiting would make
/// the server thread wait until the end of the current batch (even the creation of the generator),
/// which writing at every batch never did.
fn proto_flush_async() -> bool {
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = opt_switch(&C, "RUSTCRAFT_OPT_PROTO_FLUSH_ASYNC", true);
    #[cfg(test)]
    let on = TEST_PROTO_FLUSH_ASYNC.with(std::cell::Cell::get).unwrap_or(on);
    on
}

/// Switch `RUSTCRAFT_OPT_<name>` read once: `1` enables, `0` disables, otherwise `default`.
pub(crate) fn opt_switch(cell: &'static std::sync::OnceLock<bool>, name: &str, default: bool) -> bool {
    *cell.get_or_init(|| match rc_data::env_flags::read_os(name).as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("0") => false,
        Some("1") => true,
        _ => default,
    })
}

/// Fallback of the stronghold rings: all computed when the generator is created, before the first batch
/// (`RUSTCRAFT_OPT_RINGS_WARM`, default 1: bench on a quiet machine, crowd generation −20 %, flight
/// p99 −10 %; `=0`: lazy per stronghold).
fn rings_warm() -> bool {
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    opt_switch(&C, "RUSTCRAFT_OPT_RINGS_WARM", true)
}

/// Stronghold rings computed in full as soon as the generator has nothing left to do after its
/// first batch (/locate without waiting; `RUSTCRAFT_OPT_RINGS_BG`, default 0 until measured).
fn rings_bg() -> bool {
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    opt_switch(&C, "RUSTCRAFT_OPT_RINGS_BG", false)
}

/// Positions of `list` and their 8 neighbours, each once, in the order first met (each position
/// of the list, then its 3 × 3 block row by row). With `RUSTCRAFT_OPT_BATCH_AROUND_BITMAP` the
/// positions met are marked on a bitmap of the list's rectangle instead of a hash set (9 hash
/// insertions per position, twice per batch).
fn around(list: &[(i32, i32)]) -> Vec<(i32, i32)> {
    if rc_data::opt_switch!("RUSTCRAFT_OPT_BATCH_AROUND_BITMAP")
        && let Some(v) = around_on_bitmap(list)
    {
        return v;
    }
    around_hashed(list)
}

/// [`around`] through a hash set (old path, and lists too spread out for a bitmap).
fn around_hashed(list: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut seen = HashSet::new();
    let mut v = Vec::new();
    for &(x, z) in list {
        for dz in -1..=1 {
            for dx in -1..=1 {
                if seen.insert((x + dx, z + dz)) {
                    v.push((x + dx, z + dz));
                }
            }
        }
    }
    v
}

/// [`around`] on a bitmap; `None` when the list's rectangle is more than 4 times the positions
/// it can yield (a bitmap that large costs more to clear than the hash set).
fn around_on_bitmap(list: &[(i32, i32)]) -> Option<Vec<(i32, i32)>> {
    let rect = rc_worldgen::terrain::ChunkRect::around(list, 1)?;
    if rect.area() > 4 * 9 * list.len() {
        return None;
    }
    let mut seen = vec![false; rect.area()];
    let mut v = Vec::new();
    for &(x, z) in list {
        for dz in -1..=1 {
            for dx in -1..=1 {
                let i = rect.index(x + dx, z + dz).expect("inside the list's rectangle");
                if !seen[i] {
                    seen[i] = true;
                    v.push((x + dx, z + dz));
                }
            }
        }
    }
    Some(v)
}

/// Generator of a dimension as the world settings write it
/// (`data/minecraft/world_gen_settings.dat`), and the seed.
pub fn read_spec(world: &Path, dimension: &str) -> Option<(GenSpec, i64)> {
    read_dimension(world, dimension).map(|(spec, seed, _)| (spec, seed))
}

/// Generator settings, seed and type (the dimension's name when none is declared) of a
/// dimension of the world's generation settings.
fn read_dimension(world: &Path, dimension: &str) -> Option<(GenSpec, i64, String)> {
    let data = crate::saved_data::world_gen_settings(world).ok()?;
    let seed = data.get("seed")?.as_i64()?;
    let d = data.get("dimensions")?.get(dimension)?;
    let ty = d.get("type").and_then(Nbt::as_str).unwrap_or(dimension).to_owned();
    Some((spec_from_nbt(d.get("generator")?)?, seed, ty))
}

/// `generate_structures` setting of the world.
pub fn structures_enabled(world: &Path) -> bool {
    crate::saved_data::world_gen_settings(world).is_ok_and(|s| crate::saved_data::generates_structures(&s))
}

/// Settings written in place in the world's file, back to what a pack's file holds: a boolean is
/// a byte there, and nothing else is.
fn file_json(n: &Nbt) -> serde_json::Value {
    match n {
        Nbt::Byte(v) => (*v != 0).into(),
        Nbt::List(l) => l.iter().map(file_json).collect(),
        Nbt::Compound(c) => serde_json::Value::Object(c.iter().map(|(k, v)| (k.clone(), file_json(v))).collect()),
        _ => rc_client::world_types::nbt_json(n),
    }
}

/// Settings of a generator (`generator` compound).
pub fn spec_from_nbt(g: &Nbt) -> Option<GenSpec> {
    let json_text = |n: &Nbt| file_json(n).to_string();
    match &*crate::commands::args::id(g.get("type")?.as_str()?) {
        "minecraft:noise" => {
            let settings = match g.get("settings")? {
                Nbt::String(name) => name.clone(),
                written_in_place => json_text(written_in_place),
            };
            let bs = g.get("biome_source")?;
            let source = match &*crate::commands::args::id(bs.get("type")?.as_str()?) {
                "minecraft:multi_noise" => match (bs.get("biomes"), bs.get("preset")) {
                    (Some(_), _) => SourceSpec::MultiNoiseList(rc_worldgen::json::parse(&json_text(bs)).ok()?),
                    (None, preset) => SourceSpec::MultiNoise(preset?.as_str()?.to_owned()),
                },
                "minecraft:the_end" => SourceSpec::TheEnd,
                "minecraft:fixed" => SourceSpec::Fixed(bs.get("biome")?.as_str()?.to_owned()),
                "minecraft:checkerboard" => SourceSpec::Checkerboard {
                    biomes: match bs.get("biomes")? {
                        Nbt::String(s) => vec![s.clone()],
                        Nbt::List(l) => l.iter().filter_map(Nbt::as_str).map(str::to_owned).collect(),
                        _ => return None,
                    },
                    scale: nbtio::int(bs, "scale").map_or(2, |v| v as i32),
                },
                _ => return None,
            };
            Some(GenSpec::Noise { settings, source })
        }
        "minecraft:flat" => {
            let s = g.get("settings")?;
            let layers = nbtio::list(s.get("layers"))
                .iter()
                .filter_map(|l| Some((l.get("block")?.as_str()?.to_owned(), nbtio::int(l, "height")? as i32)))
                .collect();
            let flag = |k: &str| nbtio::int(s, k).is_some_and(|v| v != 0);
            Some(GenSpec::Flat(FlatSpec {
                layers,
                biome: s.get("biome").and_then(Nbt::as_str).unwrap_or("minecraft:plains").to_owned(),
                features: flag("features"),
                lakes: flag("lakes"),
                // List of ids, or a single id / `#tag`; absent: all.
                structure_overrides: match s.get("structure_overrides") {
                    Some(Nbt::String(v)) => Some(vec![v.clone()]),
                    Some(Nbt::List(l)) => Some(l.iter().filter_map(Nbt::as_str).map(str::to_owned).collect()),
                    _ => None,
                },
            }))
        }
        "minecraft:debug" => Some(GenSpec::Debug),
        _ => None,
    }
}

/// The type [`spec_from_nbt`] read these settings from.
fn generator_type(spec: &GenSpec) -> &'static str {
    match spec {
        GenSpec::Noise { .. } => "minecraft:noise",
        GenSpec::Flat(_) => "minecraft:flat",
        GenSpec::Debug => "minecraft:debug",
    }
}

/// `reports/` folder of the official data generator prepared with the version data
/// (biome parameter lists).
pub fn reports_dir(data: &VersionData) -> PathBuf {
    rc_data::cache_root().join(&data.version).join("generated").join("reports")
}

enum Msg {
    /// Chunks were added to the request list (`generation_requests.rs`).
    Requested,
    /// Numbered block changes of the server, for the thread's copies (`generation_block_changes.rs`).
    Blocks(u64, Vec<BlockChange>),
    /// `/reload` changed the structure templates or the block tags of the data packs: the
    /// generator is built again under these ones and handed to the commands.
    Packs(Arc<rc_worldgen::PackOverlay>, command_generators::ReleaseOnExit),
    /// Save: proto-chunks not yet written are returned (followed by an `Out::Batch`), then an
    /// end signal on the given channel.
    Flush(Sender<()>),
}

/// What the generation thread returns to the server.
pub(crate) enum Out {
    /// Full chunk, to send and save, with the entities created by its structures.
    Full(Box<Chunk>, Vec<Nbt>),
    /// Redone light of an already returned full chunk (neighbour that arrived since).
    Relight((i32, i32), Vec<LightLayer>, Vec<LightLayer>),
    /// The outputs that follow were computed with every server block change up to this message
    /// (`generation_block_changes.rs`).
    ChangesApplied(u64),
    /// Modified proto-chunk: uncompressed NBT, to write into its region.
    Proto((i32, i32), Vec<u8>),
    /// Pieces placed by this batch's decoration of starts whose starting chunk was already full
    /// (returned before, or read from disk): written into that chunk's `structures` compound where
    /// it is held (`write_placed_pieces`).
    PlacedPieces((i32, i32), Vec<rc_worldgen::structure_nbt::PlacedPiece>),
    /// Generation impossible (data missing): nothing more will be returned.
    Disabled(String),
    /// Chunk asked for but not made: its generation would read or write a chunk older than the
    /// conversion covers, or one that cannot be read here though it may be sound (left as it is on
    /// the disk). It stays empty; whether a later request may be granted: only the disk failed.
    Refused((i32, i32), bool),
    /// Saved chunk that could not be read, and why, for the host. Sent at each reading: the server
    /// may never read it itself (made again, or farther than it loads).
    FailedRead((i32, i32), String),
    /// The full chunk that follows was finished by an older version, only its part below 0 is new:
    /// it had its first animals then.
    Populated((i32, i32)),
    /// Heights read on the edges of old chunks, for those the server holds (`write_old_heights`).
    OldHeights(Vec<old_chunks::OldHeights>),
    /// End of the numbered batch: all its outputs precede this message.
    Batch(u64),
}

/// Server side of the generation thread.
pub(crate) struct Gen {
    tx: Option<Sender<Msg>>,
    pub(crate) rx: Receiver<Out>,
    /// Chunks requested and not yet returned.
    pub(crate) pending: HashSet<(i32, i32)>,
    /// Those of them not started yet, shared with the thread.
    requests: Requests,
    pub(crate) paths: RequestPaths,
    /// The requests made now pass ahead of the others (`Server::request_ahead`).
    requesting_awaited: bool,
    /// Chunks whose request was withdrawn before it started: read from disk once already
    /// (`Server::chunks_to_read`).
    given_up: HashSet<(i32, i32)>,
    thread: Option<JoinHandle<()>>,
    /// World seed (decoration seed of the animals placed at generation).
    pub(crate) seed: i64,
    /// Animals placed at chunk generation: noise generator whose settings do not
    /// forbid it (the End forbids it; flat and debug never place any).
    pub(crate) mob_gen: bool,
    /// Last batch whose outputs have all been received (`Out::Batch`).
    pub(crate) seen: u64,
    /// Last batch acknowledged to the write thread for the proto-chunks.
    acked: u64,
    /// Acknowledgements returned to the thread: proto-chunks written / full chunks saved up to this batch.
    pub(crate) written: Arc<AtomicU64>,
    pub(crate) saved: Arc<AtomicU64>,
    /// Loading-screen map (first world opened): statuses set by the thread.
    pub(crate) prep: Arc<std::sync::OnceLock<Arc<crate::prep::Prep>>>,
    /// Proto-chunks written only on eviction and at save (`RUSTCRAFT_OPT_PROTO_LAZY`).
    lazy: bool,
    /// Dimension generated by the thread.
    dimension: String,
    /// Generator of the thread, handed to the commands once built.
    thread_generator: ThreadGenerator,
    /// Block changes for the thread's copies of the full chunks.
    pub(crate) block_changes: ChangesForGenerator,
    /// Chunks received that get no first animals (`Out::Populated`).
    populated: HashSet<(i32, i32)>,
}

/// What the thread needs to generate a dimension.
pub(crate) struct Setup {
    pub data: Arc<VersionData>,
    pub world: PathBuf,
    pub dimension: String,
    pub height: Height,
    pub biome_registry: Vec<String>,
    pub spec: GenSpec,
    pub seed: i64,
    /// Type of the dimension.
    pub dimension_type: String,
    /// Generation files of the world's data packs.
    pub packs: Arc<rc_worldgen::PackOverlay>,
}

impl Setup {
    /// The noise settings forbid the animals placed with the terrain, or the generator is no noise
    /// one (it never places any).
    fn without_animals(&self) -> bool {
        let GenSpec::Noise { settings, .. } = &self.spec else { return true };
        let text = if settings.starts_with('{') {
            Some(settings.as_bytes())
        } else {
            let (ns, path) = settings.split_once(':').unwrap_or(("minecraft", settings));
            self.packs.files.get(&format!("data/{ns}/worldgen/noise_settings/{path}.json")).map(|b| &**b)
        };
        let Some(text) = text else { return settings.trim_start_matches("minecraft:") == "end" };
        let read: serde_json::Value = serde_json::from_slice(text).unwrap_or_default();
        let forbidden = &read["disable_mob_generation"];
        forbidden.as_bool().or_else(|| forbidden.as_i64().map(|n| n != 0)).unwrap_or(false)
    }
}

/// Refuses a world one of whose dimensions has no generator, like the game, which reads them all
/// before it opens a world. Asked only of a world its data packs changed or that has more than the
/// game's three dimensions: the others start as before. `started`: the dimension whose generator a
/// thread is already building, and that thread (`None`: checked elsewhere).
pub(crate) fn check_dimensions(
    data: &Arc<VersionData>,
    world: &Path,
    wgs: &crate::dims::GenSettings,
    pack: &crate::datapack::DataPack,
    (started, thread): (&str, Option<&Gen>),
) -> Result<(), crate::Error> {
    let names = wgs.dimension_names();
    if wgs.packs.is_empty() && pack.texts("dimension").is_empty() && names.len() == crate::server::DIMENSIONS.len() {
        return Ok(());
    }
    let refused = |name: &str, why: String| crate::Error::Refused(format!("dimension {name}: {why}"));
    let mut others = Vec::new();
    for name in &names {
        let height = wgs.height(data, pack, name);
        match setup_for(data, world, wgs, name, height, Vec::new()) {
            Some(setup) if name != started => others.push(setup),
            Some(_) => {}
            None if pack.get("dimension", name).is_some() => {
                let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
                return Err(refused(name, format!("unreadable generator (data/{ns}/dimension/{path}.json)")));
            }
            None => {}
        }
    }
    let failures: Vec<Option<String>> = std::thread::scope(|scope| {
        let build = |setup: &Setup| build_generator(setup, &mut SetupClock::start()).err();
        let builds: Vec<_> = others.iter().map(|setup| scope.spawn(move || build(setup))).collect();
        builds.into_iter().map(|b| b.join().unwrap_or_else(|_| Some("generator stopped".into()))).collect()
    });
    if let Some(why) = thread.and_then(Gen::failure) {
        return Err(refused(started, why));
    }
    match others.iter().zip(failures).find_map(|(setup, why)| Some((setup, why?))) {
        Some((setup, why)) => Err(refused(&setup.dimension, why)),
        None => Ok(()),
    }
}

impl Gen {
    /// Why the thread has no generator (`None`: it has one). Waits until it knows.
    fn failure(&self) -> Option<String> {
        if self.thread_generator.wait().is_some() {
            return None;
        }
        // Sent before the wait ends.
        Some(match self.rx.try_recv() {
            Ok(Out::Disabled(why)) => why,
            _ => "generator stopped".into(),
        })
    }

    pub(crate) fn start(s: Setup) -> Option<Gen> {
        Self::start_with(s, None)
    }

    /// `late_biomes`: the biome registry arrives there instead of in `s` (thread started before the
    /// server's registries are loaded; it only needs it once its generator is ready).
    fn start_with(s: Setup, late_biomes: Option<Receiver<Vec<String>>>) -> Option<Gen> {
        let seed = s.seed;
        let mob_gen = !s.without_animals();
        let (tx, rx_in) = crossbeam_channel::unbounded::<Msg>();
        let (tx_out, rx) = crossbeam_channel::unbounded::<Out>();
        #[cfg(test)]
        let keep = TEST_KEEP.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let keep = KEEP;
        #[cfg(test)]
        let pause_between_light_and_chunks = TEST_PAUSE_BETWEEN_LIGHT_AND_CHUNKS.with(std::cell::Cell::get);
        let lazy = proto_lazy();
        let (written, saved) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let acks = (written.clone(), saved.clone());
        let prep: Arc<std::sync::OnceLock<Arc<crate::prep::Prep>>> = Arc::default();
        let pr = prep.clone();
        let dimension = s.dimension.clone();
        let thread_generator = ThreadGenerator::default();
        let published = thread_generator.clone();
        let block_changes = ChangesForGenerator::default();
        let block_changes_saved = block_changes.saved.clone();
        let (requests, paths) = (Requests::default(), RequestPaths::from_switches());
        let list = requests.clone();
        // Taken on the server's thread (the tests force their switches there).
        let new_world = command_generators::take_new_world(&s.world, &s.dimension, &s.spec, s.seed, &s.packs);
        let thread = std::thread::Builder::new()
            .name("singleplayer-generation".into())
            .spawn(move || {
                let _release = ReleaseOnExit(published.clone());
                match Worker::with_generator(s, tx_out.clone(), new_world, late_biomes, Some(&published)) {
                    Ok(mut w) => {
                        w.keep = keep;
                        #[cfg(test)]
                        {
                            w.pause_between_light_and_chunks = pause_between_light_and_chunks;
                        }
                        w.prep = pr;
                        w.lazy = lazy;
                        (w.written, w.saved) = acks;
                        w.server_changes.saved = block_changes_saved;
                        w.run(&rx_in, &list, paths)
                    }
                    Err(e) => {
                        let _ = tx_out.send(Out::Disabled(e));
                    }
                }
            })
            .ok()?;
        Some(Gen {
            tx: Some(tx),
            rx,
            pending: HashSet::new(),
            requests,
            paths,
            populated: HashSet::new(),
            requesting_awaited: false,
            given_up: HashSet::new(),
            thread: Some(thread),
            seed,
            mob_gen,
            seen: 0,
            acked: 0,
            written,
            saved,
            prep,
            lazy,
            dimension,
            thread_generator,
            block_changes,
        })
    }

    /// The generation thread's generator if it was built for `dimension` with that structure
    /// setting. Waits while the thread is still building it: building another one meanwhile
    /// would cost as much, on the tick.
    pub(crate) fn thread_generator(&self, dimension: &str, structures: bool) -> Option<Arc<DimGen>> {
        if self.dimension == dimension {
            self.thread_generator.wait();
        }
        self.thread_generator_if_built(dimension, structures)
    }

    /// [`Gen::thread_generator`] without waiting: `None` too while the thread is still building it.
    pub(crate) fn thread_generator_if_built(&self, dimension: &str, structures: bool) -> Option<Arc<DimGen>> {
        let built = self.thread_generator.get().filter(|_| self.dimension == dimension)?.as_ref()?;
        (built.structures == structures).then(|| built.dg.clone())
    }

    /// The generation thread's generator for `dimension` if it is already built, without waiting.
    pub(crate) fn built_generator(&self, dimension: &str) -> Option<&DimGen> {
        let built = self.thread_generator.get()?.as_ref()?;
        (self.dimension == dimension).then_some(&*built.dg)
    }

    /// The chunks made from now on follow `packs` (`/reload`).
    pub(crate) fn reload_packs(&mut self, packs: Arc<rc_worldgen::PackOverlay>) {
        let generator = ThreadGenerator::default();
        let message = Msg::Packs(packs, command_generators::ReleaseOnExit(generator.clone()));
        if self.tx.as_ref().is_some_and(|tx| tx.send(message).is_ok()) {
            self.thread_generator = generator;
        }
    }

    /// Asks the thread for its proto-chunks not yet written (lazy write only); returns
    /// the end-signal channel (outputs then all in `rx`).
    fn flush(&self) -> Option<Receiver<()>> {
        let tx = self.tx.as_ref().filter(|_| self.lazy)?;
        let (done, wait) = crossbeam_channel::bounded(1);
        tx.send(Msg::Flush(done)).ok()?;
        Some(wait)
    }

    /// Sends the pending block changes of the chunks the thread may still read, `chunks` being those
    /// of the server.
    pub(crate) fn send_block_changes(&mut self, chunks: &HashMap<(i32, i32), Option<Box<Chunk>>>) {
        let loaded = |p: (i32, i32)| chunks.get(&p).and_then(Option::as_ref);
        let old_terrain = |p| loaded(p).is_some_and(|c| c.root.get("blending_data").is_some());
        let Some((number, changes)) = self.block_changes.next_message(|p| loaded(p).is_some(), old_terrain) else {
            return;
        };
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::Blocks(number, changes));
        }
    }

    /// Request for full chunks (in priority order; see `generation_requests.rs` for what changes it
    /// afterwards).
    pub(crate) fn want(&mut self, list: Vec<(i32, i32)>) {
        self.want_ranked(list, if self.requesting_awaited { Rank::Awaited } else { Rank::View });
    }

    fn want_ranked(&mut self, list: Vec<(i32, i32)>, rank: Rank) {
        let list: Vec<(i32, i32)> = list.into_iter().filter(|p| self.pending.insert(*p)).collect();
        if list.is_empty() {
            return;
        }
        self.requests.add(list, rank);
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::Requested);
        }
    }

    /// Stop: the thread finishes every request left in the list (none after
    /// `Server::abandon_generation`), hands over its unfinished chunks and ends; its outputs stay
    /// readable in `rx`.
    pub(crate) fn stop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Terrain,
    Decorated,
    Full,
}

struct Slot {
    c: Box<DecoChunk>,
    stage: Stage,
    /// Full chunk read from disk: read-only neighbour, never rewritten.
    disk_full: bool,
    dirty: bool,
    /// Block entities read from disk with the chunk.
    bes: Vec<Nbt>,
    /// Batch of its last send to the server (proto-chunk written or full chunk), 0: never.
    sent: u64,
    /// Structure references walked for the terrain of a chunk generated here, kept until its
    /// decoration uses them (a chunk read from disk has none: they are walked again).
    terrain_references: Option<TerrainReferences>,
}

impl Slot {
    /// Proto-chunk modified since its last send (to write before evicting it).
    fn unwritten(&self) -> bool {
        self.dirty && self.stage < Stage::Full && !self.disk_full
    }
}

/// Chunk evicted from the table whose latest version may not be on disk yet
/// (the server writes it on another thread, later): reread from here, never from disk, until
/// the acknowledgement has covered it.
enum Parked {
    /// Proto-chunk sent: kept whole until the write thread's acknowledgement.
    Proto(Slot),
    /// Full chunk returned to the server (written only at save): it only serves as a
    /// read neighbour (light, post-processing), only its blocks are kept, as runs.
    Full { runs: Vec<(u32, u32)>, min_y: i32, height: i32, sent: u64 },
}

/// Runs (state, length) of a block array.
fn pack(blocks: &[u32]) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &b in blocks {
        match runs.last_mut() {
            Some((s, n)) if *s == b => *n += 1,
            _ => runs.push((b, 1)),
        }
    }
    runs.shrink_to_fit();
    runs
}

fn unpack(runs: &[(u32, u32)], out: &mut Vec<u32>) {
    out.clear();
    for &(s, n) in runs {
        out.extend(std::iter::repeat_n(s, n as usize));
    }
}

/// Full chunk set aside as runs, rebuilt around its unpacked blocks: its 393 KB of blocks are
/// written once by the unpacking instead of zeroed first.
fn chunk_from_runs((x, z): (i32, i32), runs: &[(u32, u32)], min_y: i32, height: i32) -> DecoChunk {
    let mut blocks = Vec::with_capacity((16 * 16 * height) as usize);
    unpack(runs, &mut blocks);
    DecoChunk::with_blocks(x, z, min_y, height, blocks)
}

/// The start list of a chunk, held.
type HeldStarts = Arc<Vec<rc_worldgen::structure::Start>>;

pub(crate) struct Worker {
    data: Arc<VersionData>,
    states: States,
    /// What the generator was built from (without the biome registry).
    setup: Setup,
    /// Shared with the server's commands (`RUSTCRAFT_OPT_SHARE_WORKER_GENERATOR`).
    dg: Arc<DimGen>,
    /// The generator was built with the structures enabled (world setting).
    structures: bool,
    /// Generation data shared (`WorldData::shared`): held as long as the generator lives,
    /// so that `/locate`, `/place` and the other dimensions reuse them without rereading the jar.
    world_data: Arc<WorldData>,
    light: rc_light::LightTables,
    has_sky: bool,
    dim: Dimension,
    height: Height,
    map: HashMap<(i32, i32), Slot>,
    biomes: BiomeCache,
    out: Sender<Out>,
    pub(crate) order: DecorOrder,
    /// Feature types encountered that are not reproduced (name → count).
    missing: std::collections::BTreeMap<String, u32>,
    /// Structure starts read from a "structure_starts" proto-chunk on disk (map
    /// references included), carried over as is when this chunk is generated.
    saved_structures: HashMap<(i32, i32), Nbt>,
    /// Chunks on disk older than the conversion covers, or that cannot be read here though they may
    /// be sound (unknown compression, newer version, disk failure): never generated over nor
    /// written, and no chunk whose generation would read or write one is made
    /// (`refuse_next_to_too_old`). Whether a later read may give it: only the disk failed.
    too_old: HashMap<(i32, i32), bool>,
    /// Cap of chunks kept in memory (`KEEP`; lowered by the tests).
    keep: usize,
    /// Name of the dimension (memory pickup).
    dim_name: String,
    /// Evicted chunks not yet covered by an acknowledgement (reread from here before the disk).
    parked: HashMap<(i32, i32), Parked>,
    /// Full chunks returned by this thread since it started, never removed: reread from disk, they
    /// stay ours (relit) and count as full for eviction (`generation_returned_chunks.rs`).
    made: ReturnedChunks,
    /// Number of the current batch (1 for the first).
    seq: u64,
    /// Server acknowledgements: proto-chunks written / full chunks saved up to the given batch
    /// (never advanced without a server: generation without a thread, new world).
    written: Arc<AtomicU64>,
    saved: Arc<AtomicU64>,
    /// Loading-screen map, set by the server (empty: nothing to mark).
    prep: Arc<std::sync::OnceLock<Arc<crate::prep::Prep>>>,
    /// Proto-chunks written only on eviction and at flush (`RUSTCRAFT_OPT_PROTO_LAZY`).
    lazy: bool,
    /// Per-phase clocks of each batch, logged (`RUSTCRAFT_GENLOG`; forced by the tests).
    timed: bool,
    /// Phases of the last batch measured (`timed` only).
    last_timing: Option<BatchTiming>,
    /// Block changes the server made in the full chunks this thread may still read.
    server_changes: ServerChanges,
    /// Light of the marked mushrooms settled from the blocks when they are enough
    /// (`RUSTCRAFT_OPT_MUSHROOM_LIGHT_DECISION`, default on; `0`: every target with one is lit).
    mushroom_light_decision: bool,
    /// The mushrooms the blocks alone do not settle are settled by a propagation over the cells
    /// within two steps (`RUSTCRAFT_OPT_MUSHROOM_LIGHT_NEARBY_SEARCH`, default on; `0`: their chunk is lit).
    mushroom_light_nearby_search: bool,
    /// Entities of a new full chunk handed over when it leaves instead of copied, and a chunk set
    /// aside rebuilt without first zeroing its blocks (`RUSTCRAFT_OPT_GENERATION_WITHOUT_COPIES`,
    /// default on).
    without_copies: bool,
    /// The eviction tests for chunks surrounded by full ones only around what changed since the
    /// last one (`RUSTCRAFT_OPT_INCREMENTAL_EVICTION`, default on; `0`: every chunk at every batch).
    incremental_eviction: bool,
    /// Positions put into the table or made full since the last eviction.
    changed_since_eviction: Vec<(i32, i32)>,
    /// Start lists with a spider corridor whose spawner this thread placed, by starting chunk: held,
    /// so that the start cache keeps them when it empties. A list computed again would place the
    /// spawner a second time in the corridor's next chunk whenever its starting chunk is with the
    /// server, not saved yet.
    placed_corridors: HashMap<(i32, i32), HeldStarts>,
    /// Chunks of an older version near those made here; `None` only while they are looked for.
    old_chunks: Option<OldChunks>,
    /// Tests: pause between the relights and the new chunks of each batch, so that the server
    /// takes them in two polls.
    #[cfg(test)]
    pause_between_light_and_chunks: std::time::Duration,
    /// Tests: each settled mushroom light checked against the full light, each eviction against the
    /// full scan and the full sort (off in the benches only).
    #[cfg(test)]
    check_new_paths: bool,
    /// Tests: the full chunks leave with their marks untouched, like a chunk of the game which
    /// nothing has made active yet.
    #[cfg(test)]
    pub(crate) keep_marks: bool,
    /// Tests: chunks evicted as surrounded by full ones since the thread started.
    #[cfg(test)]
    evicted_surrounded: usize,
}

/// Decoration order of a batch (the result at the borders depends on it, as in the game).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DecorOrder {
    /// Classes (cx mod 3, cz mod 3) increasing, regions of a class in parallel.
    #[default]
    Classes,
    ClassesReversed,
    /// One chunk at a time, list in reverse.
    Sequential,
    /// One chunk at a time, as this list has them (the order another program decorated them in);
    /// those it does not have come last.
    Known(Vec<(i32, i32)>),
}

/// Generation data of a world: the game's, changed by its data packs.
pub(crate) fn world_data(
    data: &VersionData,
    packs: &Arc<rc_worldgen::PackOverlay>,
) -> Result<Arc<WorldData>, String> {
    let jar = crate::registries::client_jar(data).ok_or("game jar not found")?;
    let reports = reports_dir(data);
    WorldData::shared(&jar, reports.is_dir().then_some(reports.as_path()), data, packs)
        .map_err(|e| format!("generation data: {e}"))
}

/// Generation data and generator of a dimension, as the world settings describe them.
fn build_generator(s: &Setup, setup: &mut SetupClock) -> Result<(Arc<WorldData>, BuiltGenerator), String> {
    let wd = world_data(&s.data, &s.packs)?;
    setup.lap("game data");
    let mut dg = DimGen::with_height(&wd, &s.spec, &s.dimension, s.height.bottom_and_blocks(), s.seed)
        .map_err(|e| format!("generator: {e}"))?;
    setup.lap("dimension generator");
    let structures = structures_enabled(&s.world);
    if structures {
        dg.enable_structures(&wd).map_err(|e| format!("structures : {e}"))?;
        setup.lap("structures");
        if rings_warm() {
            dg.warm_rings();
            setup.lap("stronghold rings");
        }
    }
    Ok((wd, BuiltGenerator { dg: Arc::new(dg), structures }))
}

impl Worker {
    pub(crate) fn new(s: Setup, out: Sender<Out>) -> Result<Worker, String> {
        Self::with_generator(s, out, None, None, None)
    }

    /// `new_world`: generation data and generator left by the creation of this world
    /// (`RUSTCRAFT_OPT_KEEP_NEW_WORLD_DATA`, `RUSTCRAFT_OPT_REUSE_SPAWN_GENERATOR`);
    /// `late_biomes`: biome registry sent by the server once loaded (`RUSTCRAFT_OPT_EARLY_GENERATOR_START`);
    /// `publish`: where the generator is handed to the server's commands as soon as it is ready
    /// (before the biome registry is awaited: a command never waits on the registries).
    pub(crate) fn with_generator(
        mut s: Setup,
        out: Sender<Out>,
        new_world: Option<(Arc<WorldData>, Option<BuiltGenerator>)>,
        late_biomes: Option<Receiver<Vec<String>>>,
        publish: Option<&ThreadGenerator>,
    ) -> Result<Worker, String> {
        let t = std::time::Instant::now();
        let mut setup = SetupClock::start();
        let (wd, built) = match new_world {
            // A data pack added since the creation may have changed the world's height.
            Some((wd, Some(built)))
                if built.structures == structures_enabled(&s.world)
                    && (built.dg.min_y, built.dg.height) == s.height.bottom_and_blocks() =>
            {
                setup.lap("generator of the spawn search");
                (wd, built)
            }
            // The kept data stay held while the generator is built: the shared data are found again.
            kept => {
                let built = build_generator(&s, &mut setup);
                drop(kept);
                built?
            }
        };
        if let Some(p) = publish {
            let _ = p.set(Some(built.clone()));
        }
        let BuiltGenerator { dg, structures } = built;
        let has_sky = s.data.dimension_types.iter().find(|t| t.name == s.dimension_type).is_none_or(|t| t.has_skylight);
        // Unchanged reading of the bench ("generator ready"): the tables below come after it.
        eprintln!("singleplayer: generator {} ready in {:.0} ms", s.dimension, t.elapsed().as_secs_f64() * 1e3);
        let biome_registry = match late_biomes {
            Some(rx) => rx.recv().map_err(|_| "server closed before its registries were loaded")?,
            None => std::mem::take(&mut s.biome_registry),
        };
        let states = States::new(&s.data, biome_registry);
        setup.lap("block states, after ready");
        let light = rc_light::LightTables::new(&s.data);
        setup.lap("light tables, after ready");
        let timed = generation_log();
        if timed {
            eprintln!("{}", setup.line(&s.dimension));
        }
        let old_chunks = Some(OldChunks::new(&dg.blocks));
        Ok(Worker {
            states,
            light,
            dim: Dimension::new(&s.world, &s.dimension, s.height)
                .with_generator(Some(generator_type(&s.spec)))
                .with_seed(s.seed),
            height: s.height,
            data: s.data.clone(),
            dg,
            structures,
            world_data: wd,
            has_sky,
            map: HashMap::new(),
            biomes: BiomeCache::default(),
            out,
            order: DecorOrder::Classes,
            missing: Default::default(),
            saved_structures: HashMap::new(),
            too_old: HashMap::new(),
            keep: KEEP,
            dim_name: s.dimension.clone(),
            setup: s,
            parked: HashMap::new(),
            made: ReturnedChunks::new(rc_data::opt_switch!("RUSTCRAFT_OPT_RETURNED_CHUNKS_BITMAP")),
            seq: 0,
            written: Arc::default(),
            saved: Arc::default(),
            prep: Arc::default(),
            lazy: proto_lazy(),
            timed,
            last_timing: None,
            server_changes: ServerChanges::default(),
            mushroom_light_decision: rc_data::opt_switch!("RUSTCRAFT_OPT_MUSHROOM_LIGHT_DECISION"),
            mushroom_light_nearby_search: rc_data::opt_switch!("RUSTCRAFT_OPT_MUSHROOM_LIGHT_NEARBY_SEARCH"),
            without_copies: rc_data::opt_switch!("RUSTCRAFT_OPT_GENERATION_WITHOUT_COPIES"),
            incremental_eviction: rc_data::opt_switch!("RUSTCRAFT_OPT_INCREMENTAL_EVICTION"),
            changed_since_eviction: Vec::new(),
            placed_corridors: HashMap::new(),
            old_chunks,
            #[cfg(test)]
            pause_between_light_and_chunks: std::time::Duration::ZERO,
            #[cfg(test)]
            check_new_paths: true,
            #[cfg(test)]
            keep_marks: false,
            #[cfg(test)]
            evicted_surrounded: 0,
        })
    }

    /// Status reached by chunks of the batch, on the loading-screen map.
    fn mark(&self, list: &[(i32, i32)], s: crate::prep::Status) {
        if let Some(p) = self.prep.get() {
            for &q in list {
                p.raise(q, s);
            }
        }
    }

    /// Message received: server changes and flush done on the spot (between two batches).
    fn take(&mut self, m: Msg) {
        match m {
            // It only wakes the thread, which reads the list itself.
            Msg::Requested => {}
            Msg::Blocks(number, changes) => self.apply_server_changes(number, changes),
            Msg::Packs(packs, publish) => self.rebuild_under(packs, &publish.0),
            Msg::Flush(done) => {
                self.flush();
                let _ = done.send(());
            }
        }
    }

    /// The generator built again under the reloaded data packs; the old one stays if they do not
    /// make one.
    fn rebuild_under(&mut self, packs: Arc<rc_worldgen::PackOverlay>, publish: &ThreadGenerator) {
        let before = std::mem::replace(&mut self.setup.packs, packs);
        match build_generator(&self.setup, &mut SetupClock::start()) {
            Ok((world_data, built)) => {
                let placed: Vec<_> =
                    self.placed_corridors.keys().map(|&q| (q, self.dg.starts_nbt(q.0, q.1))).collect();
                (self.world_data, self.dg, self.structures) = (world_data, built.dg, built.structures);
                self.placed_corridors.clear();
                // What was read under the former generator is read again.
                self.old_chunks = Some(OldChunks::new(&self.dg.blocks));
                for (q, starts) in placed {
                    // The chunk keeps its starts, the spawners placed with them.
                    self.dg.limit_starts(q, Some(&Nbt::Compound(vec![("starts".into(), starts)])), DrawnStarts::Nothing);
                    self.placed_corridors.insert(q, self.dg.structure_starts(q.0, q.1));
                }
                // They hold the structure starts of the old generator.
                for slot in self.map.values_mut() {
                    slot.terrain_references = None;
                }
            }
            Err(e) => {
                eprintln!("singleplayer: generator {} not reloaded: {e}", self.dim_name);
                self.setup.packs = before;
            }
        }
        let _ = publish.set(Some(BuiltGenerator { dg: self.dg.clone(), structures: self.structures }));
    }

    fn run(&mut self, rx: &Receiver<Msg>, requests: &Requests, paths: RequestPaths) {
        // Full rings to compute at the first idle time after a batch.
        let mut rings_pending = rings_bg();
        let mut batches = 0usize;
        loop {
            // The batch first, the messages after it: the block changes its light must show were sent
            // before its request, so they are among the messages applied here.
            let batch = requests.next_batch(BATCH, paths);
            let mut received = false;
            let closed = loop {
                match rx.try_recv() {
                    Ok(m) => {
                        self.take(m);
                        received = true;
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => break false,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => break true,
                }
            };
            if batch.is_empty() {
                if received {
                    // Chunks may have been requested since the list was read.
                    continue;
                }
                if closed {
                    // Closing (no request left): remaining proto-chunks returned before the save.
                    self.flush();
                    return;
                }
                // Idle: the server may forget the changes just applied (no batch reports them).
                self.report_server_changes_seen();
                if rings_pending && batches > 0 {
                    rings_pending = false;
                    let t = std::time::Instant::now();
                    self.dg.warm_rings();
                    if rc_data::env_flag!("RUSTCRAFT_GENLOG") {
                        let ms = t.elapsed().as_secs_f64() * 1e3;
                        eprintln!("singleplayer: stronghold rings computed in {ms:.1} ms");
                    }
                    continue;
                }
                // Blocking wait only without work; an error is the closing, seen at the next turn.
                if let Ok(m) = rx.recv() {
                    self.take(m);
                }
                continue;
            }
            let t = std::time::Instant::now();
            let n = self.process(&batch);
            batches += 1;
            if rc_data::env_flag!("RUSTCRAFT_GENLOG") {
                eprintln!("singleplayer: generated {n} chunks in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            }
        }
    }

    /// Chunk kept in memory (full as long as a neighbour is not).
    pub(crate) fn chunk(&self, p: (i32, i32)) -> Option<&DecoChunk> {
        self.map.get(&p).map(|s| &*s.c)
    }

    pub(crate) fn dim_gen(&self) -> &DimGen {
        &self.dg
    }

    /// Generation data and generator, for the server that opens the world just created.
    pub(crate) fn into_generator(self) -> (Arc<WorldData>, BuiltGenerator) {
        (self.world_data, BuiltGenerator { dg: self.dg, structures: self.structures })
    }

    pub(crate) fn states(&self) -> &States {
        &self.states
    }

    fn stage(&self, p: (i32, i32)) -> Option<Stage> {
        self.map.get(&p).map(|s| s.stage)
    }

    /// The neighbours of `targets` (themselves included) not decorated yet, to decorate first.
    fn to_decorate_around(&self, targets: &[(i32, i32)]) -> Vec<(i32, i32)> {
        around(targets).into_iter().filter(|&p| self.stage(p).is_none_or(|s| s == Stage::Terrain)).collect()
    }

    /// Removes from `targets` (true if any) those whose generation would read or write a chunk
    /// too old to convert: one in their 3 × 3, or next to a neighbour still to decorate (its
    /// features reach one chunk around). Such a chunk is never made over the old one, and the
    /// server is told so (`Out::Refused`): it stays empty rather than overwrite the player's.
    fn refuse_next_to_too_old(&mut self, targets: &mut Vec<(i32, i32)>) -> bool {
        if self.too_old.is_empty() {
            return false;
        }
        let near = |(x, z): (i32, i32)| (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| (x + dx, z + dz)));
        // Those the generation of `t` would touch: whether a later read may give them all.
        let in_reach = |t: (i32, i32)| {
            let touched = near(t).flat_map(|p| {
                let to_decorate = self.stage(p).is_none_or(|s| s == Stage::Terrain);
                std::iter::once(p).chain(near(p).filter(move |_| to_decorate))
            });
            touched.filter_map(|q| self.too_old.get(&q).copied()).reduce(|a, b| a && b)
        };
        let asked = targets.len();
        targets.retain(|&t| match in_reach(t) {
            None => true,
            Some(later) => {
                let _ = self.out.send(Out::Refused(t, later));
                false
            }
        });
        targets.len() < asked
    }

    fn conv(&self) -> Conv<'_> {
        Conv::new(&self.data, &self.states, &self.dg.blocks, self.height, &self.dg.biome_names)
    }

    /// Makes the requested chunks full; returns their number.
    pub(crate) fn process(&mut self, batch: &[(i32, i32)]) -> usize {
        let mut clock = BatchClock::start(self.timed);
        // A full chunk evicted but not yet saved stays full (never redone).
        self.restore(batch);
        let targets: Vec<(i32, i32)> =
            batch.iter().copied().filter(|&p| self.stage(p) != Some(Stage::Full) || self.map[&p].disk_full).collect();
        if targets.is_empty() {
            return 0;
        }
        self.seq += 1;
        // (1) Neighbours of the targets, then neighbours of those to decorate: reread from disk if they are there.
        // A full chunk evicted without an overlay (`evict`) only has full chunks within two chunks:
        // it is never in these lists nor a neighbour of a relight.
        let mut targets = targets;
        self.load(&around(&targets));
        let mut decorate = self.to_decorate_around(&targets);
        let mut terrain: Vec<(i32, i32)> = around(&decorate);
        self.load(&terrain);
        if self.refuse_next_to_too_old(&mut targets) {
            if targets.is_empty() {
                // The numbered batch still ends (nothing made).
                let _ = self.out.send(Out::Batch(self.seq));
                return 0;
            }
            decorate = self.to_decorate_around(&targets);
            terrain = around(&decorate);
        }
        self.look_for_old_chunks(&terrain, &[]);
        clock.lap(Phase::Load);
        // (2) Terrain of the missing ones, in parallel.
        let missing: Vec<(i32, i32)> = terrain.into_iter().filter(|p| !self.map.contains_key(p)).collect();
        if !missing.is_empty() {
            self.dg.prepare_biomes(&mut self.biomes, &missing);
            clock.lap(Phase::Biomes);
            // Structure starts read from disk for these chunks: handed over, not copied.
            let saved: Vec<Option<Nbt>> = missing.iter().map(|p| self.saved_structures.remove(p)).collect();
            let near = |p: &(i32, i32)| self.old_chunks.as_ref().filter(|old| old.near(*p));
            let near_old: Vec<(i32, i32)> = missing.iter().copied().filter(|p| near(p).is_some()).collect();
            let as_they_are = self.biomes_near_old(&near_old);
            let g = &self.dg;
            let cache = &self.biomes;
            let made: Vec<(DecoChunk, Option<TerrainReferences>)> = missing
                .par_iter()
                .zip(saved)
                .map(|(&(x, z), saved)| match near(&(x, z)) {
                    None => g.terrain_with_structures(x, z, cache, saved),
                    Some(old) => {
                        let around = OldSurroundings { old: &|p| old.at(p), biomes: &as_they_are };
                        g.terrain_near_old((x, z), around, saved)
                    }
                })
                .collect();
            clock.lap(Phase::Terrain);
            self.changed_since_eviction.extend(&missing);
            for (c, terrain_references) in made {
                self.map.insert(
                    (c.cx, c.cz),
                    Slot {
                        c: Box::new(c),
                        stage: Stage::Terrain,
                        disk_full: false,
                        dirty: true,
                        bes: Vec::new(),
                        sent: 0,
                        terrain_references,
                    },
                );
            }
            if self.biomes.chunks.len() > 20_000 {
                self.biomes = BiomeCache::default();
            }
            self.mark(&missing, crate::prep::Status::Terrain);
        }
        // (3) Decoration by disjoint classes.
        let todo: Vec<(i32, i32)> =
            decorate.iter().copied().filter(|&p| self.stage(p) == Some(Stage::Terrain)).collect();
        clock.lap(Phase::Bookkeeping);
        let live = self.hold_starts_over(&todo);
        self.read_back_far_corridors(&todo);
        self.decorate(&todo, &mut clock);
        self.record_far_corridors(&todo);
        // Before any full chunk of the batch: whoever receives a full chunk has received what the
        // batch placed for the starts of the chunks returned before it.
        self.send_pieces_placed_far_from_their_start(&todo);
        self.placed_corridors
            .extend(live.into_iter().filter(|(_, l)| rc_worldgen::structure_nbt::spider_spawner_placed(l)));
        clock.lap(Phase::Decoration);
        self.mark(&todo, crate::prep::Status::Features);
        clock.lap(Phase::Bookkeeping);
        // (4) Post-processing, light and conversion of the targets.
        for p in &targets {
            let Some(s) = self.map.get_mut(p) else { continue };
            if s.disk_full {
                // Read full from disk, it leaves as a full chunk all the same: the server does not
                // hold it yet and drops the batch's far pieces for it, so it takes them here.
                self.dg.refresh_placement_state(&mut s.c);
                continue;
            }
            let mut c = std::mem::replace(&mut s.c, placeholder());
            // The marks it leaves (fluids to flow, shapes only the server knows) go with the chunk.
            self.post_process_target(*p, &mut c, &mut clock);
            // Last write of its structure pieces before the chunk leaves as a full chunk.
            self.dg.refresh_placement_state(&mut c);
            if let Some(s) = self.map.get_mut(p) {
                s.c = c;
            }
        }
        clock.lap(Phase::PostProcessing);
        let conv = self.conv();
        let map = &self.map;
        let light = &self.light;
        let height = self.height.sections as i32 * 16;
        let has_sky = self.has_sky;
        // Scans of the columns read by the batch's lighting, done once per chunk (and not
        // by each of the 9 lightings that read it): the blocks no longer change until the end of the
        // batch (post-processing finished; `load` only adds missing ones).
        let mut scans: HashMap<(i32, i32), rc_light::ColumnScan> = HashMap::new();
        let cache = full_cache();
        if cache {
            scan_missing(&mut scans, map, light, height, &around(&targets));
        }
        let without_copies = self.without_copies;
        let fulls: Vec<(Chunk, Vec<Nbt>)> = targets
            .par_iter()
            .filter_map(|&p| {
                let s = map.get(&p)?;
                let (sky, block) = light_alone(light, map, &scans, p, height, has_sky);
                // Without copies, the entities are taken when the chunk leaves (`send_new_chunks`).
                let entities = if without_copies { Vec::new() } else { s.c.entities.clone() };
                Some((conv.full_chunk(&s.c, sky, block, 0, &s.bes), entities))
            })
            .collect();
        clock.lap(Phase::LightAndConversion);
        // Neighbours already full (generated here): light redone with the newcomers.
        let mut relit: Vec<(i32, i32)> = Vec::new();
        for &(x, z) in &targets {
            for i in 0..9 {
                let q = (x + i % 3 - 1, z + i / 3 - 1);
                if !targets.contains(&q)
                    && !relit.contains(&q)
                    && map.get(&q).is_some_and(|s| s.stage == Stage::Full && !s.disk_full)
                {
                    relit.push(q);
                }
            }
        }
        drop(conv);
        // Their marks left with them.
        for p in &targets {
            if let Some(s) = self.map.get_mut(p) {
                s.c.post_process = Vec::new();
            }
        }
        // Their evicted neighbours count as if they had stayed: overlay, then disk.
        self.load(&around(&relit));
        let (map, light) = (&self.map, &self.light);
        if cache {
            scan_missing(&mut scans, map, light, height, &around(&relit));
        }
        let relights: Vec<Relit> = relit
            .par_iter()
            .map(|&p| {
                let (sky, block) = light_alone(light, map, &scans, p, height, has_sky);
                (p, sky, block)
            })
            .collect();
        clock.lap(Phase::Relight);
        if rc_data::env_flag!("RUSTCRAFT_GENLOG") {
            eprintln!(
                "singleplayer: light of {} new chunks, {} relit neighbours, {} columns scanned",
                targets.len(),
                relit.len(),
                scans.len()
            );
        }
        let n = fulls.len();
        self.mark(&targets, crate::prep::Status::Light);
        // The neighbours' new light leaves BEFORE the new chunks. The server takes whatever has
        // arrived when it polls, and a relight carries the whole light of a chunk computed from this
        // thread's copy of the blocks: sent after the new chunks, it could reach the server only
        // after ticks that changed that neighbour (a fluid flowing, a block placed) and overwrite
        // the light the server had set there, so the saved world depended on thread timing (4-core
        // runners, loaded machines). Sent first, it is taken no later than the chunk that caused it.
        // Before both: the server changes this light includes (the server relights the later ones).
        self.report_server_changes_seen();
        self.send_relights(relights);
        // No sleep at all when the pause is zero: on Windows a zero sleep still yields the thread,
        // which would make every test batch time differently from the game right at this point.
        #[cfg(test)]
        if !self.pause_between_light_and_chunks.is_zero() {
            std::thread::sleep(self.pause_between_light_and_chunks);
        }
        self.send_new_chunks(fulls);
        clock.lap(Phase::Sending);
        // (5) Modified proto-chunks to disk: at every batch (old path); otherwise on
        // eviction (`evict`) and at save (`flush`) only.
        if !self.lazy {
            let dirty = self.unwritten();
            self.send_protos(&dirty);
            clock.lap(Phase::ProtoChunks);
        }
        self.evict(targets[0]);
        clock.lap(Phase::Eviction);
        if crate::mem_stats::enabled() {
            let mut g = crate::mem_stats::Gen {
                biome_cache: self.biomes.chunks.len() as u64,
                returned: self.made.len() as u64,
                returned_bytes: self.made.heap_bytes() as u64,
                ..Default::default()
            };
            for s in self.map.values() {
                *match s.stage {
                    Stage::Terrain => &mut g.terrain,
                    Stage::Decorated => &mut g.decorated,
                    Stage::Full => &mut g.full,
                } += 1;
                g.disk_full += u64::from(s.disk_full);
                g.blocks += (s.c.blocks.capacity() * size_of::<u32>()) as u64;
            }
            g.parked = self.parked.len() as u64;
            for p in self.parked.values() {
                g.parked_bytes += match p {
                    Parked::Proto(s) => s.c.blocks.capacity() * size_of::<u32>(),
                    Parked::Full { runs, .. } => runs.capacity() * size_of::<(u32, u32)>(),
                } as u64;
            }
            crate::mem_stats::publish_gen(&self.dim_name, g);
        }
        let _ = self.out.send(Out::Batch(self.seq));
        clock.lap(Phase::Bookkeeping);
        self.log_batch(clock, n);
        n
    }

    /// Post-processing of target `p`, its chunk `c` taken out of the table. Its marked mushrooms read
    /// the light of the chunk: settled from the blocks when they are enough
    /// (`generation_mushroom_light.rs`), otherwise the full light of its 3 × 3 chunks on its blocks
    /// before post-processing.
    fn post_process_target(&mut self, p: (i32, i32), c: &mut DecoChunk, clock: &mut BatchClock) {
        #[cfg(test)]
        if self.keep_marks {
            return;
        }
        let (map, b) = (&self.map, &self.dg.blocks);
        let outside = |q: [i32; 3]| -> u32 {
            match map.get(&(q[0] >> 4, q[2] >> 4)) {
                Some(o) if !o.c.blocks.is_empty() => o.c.blocks[o.c.index(q[0], q[1], q[2])],
                _ => b.default_state(b.k.air),
            }
        };
        let mushrooms = mushroom_light::marked_mushrooms(c, b);
        if mushrooms.is_empty() {
            rc_worldgen::decor_region::post_process_full(c, b, &outside);
            return;
        }
        let (x, z) = p;
        let columns: rc_light::Columns = std::array::from_fn(|i| {
            let q = (x + i as i32 % 3 - 1, z + i as i32 / 3 - 1);
            if q == p { Some(&c.blocks[..]) } else { map.get(&q).map(|s| &s.c.blocks[..]) }
        });
        let height = self.height.sections as i32 * 16;
        let zone = LightZone {
            tables: &self.light,
            columns,
            height,
            has_sky: self.has_sky,
            search_nearby: self.mushroom_light_nearby_search,
        };
        let mut counts = MushroomLightCounts::default();
        let settled = if self.mushroom_light_decision {
            mushroom_light::settle_mushroom_light(&zone, b, c, &mushrooms, &mut counts)
        } else {
            counts.record(mushroom_light::MushroomLight::NeedsFullLight, mushrooms.len() as u64);
            None
        };
        clock.mushrooms_settled(&counts);
        let (min_y, has_sky) = (c.min_y, self.has_sky);
        if let Some(levels) = settled {
            #[cfg(test)]
            if self.check_new_paths {
                mushroom_light::check_against_full_light(&zone, c, b, &levels);
            }
            // Never missed: post-processing only reads the light of marks that held a mushroom before it.
            let bright = |q: [i32; 3]| levels.iter().find(|(m, _)| *m == q).map_or(0, |&(_, level)| level);
            rc_worldgen::decor_region::post_process_full_lit(c, b, &outside, Some(&bright));
            return;
        }
        clock.mushroom_chunk();
        let sheets = rc_light::light_chunk(zone.tables, zone.columns, height, has_sky);
        let bright = |q: [i32; 3]| mushroom_light::raw_light_in(&sheets, min_y, has_sky, q);
        rc_worldgen::decor_region::post_process_full_lit(c, b, &outside, Some(&bright));
    }

    /// Pieces just placed (`decorated`: the chunks decorated now) of starts born outside those
    /// chunks' regions, sent for each starting chunk that is no proto-chunk of this thread any more
    /// (returned full, or full on disk): the server writes them into the chunk it holds, as the
    /// game's starting chunk holds the live start. A proto-chunk here takes them when it becomes
    /// full (the flag of a spider corridor at once, `record_far_corridors`); a starting chunk
    /// inside a decorated region is rewritten by the decoration itself.
    fn send_pieces_placed_far_from_their_start(&self, decorated: &[(i32, i32)]) {
        let mut starts: Vec<(i32, i32)> = Vec::new();
        for &p in decorated {
            let Some(structures) = self.map.get(&p).and_then(|s| s.c.structures.as_ref()) else { continue };
            for q in rc_worldgen::structure_nbt::referenced_start_chunks(structures) {
                let in_region = (q.0 - p.0).abs() <= 1 && (q.1 - p.1).abs() <= 1;
                if !in_region && !self.holds_proto(q) && !starts.contains(&q) {
                    starts.push(q);
                }
            }
        }
        for q in starts {
            let pieces = self.dg.placed_pieces(q.0, q.1);
            if !pieces.is_empty() {
                let _ = self.out.send(Out::PlacedPieces(q, pieces));
            }
        }
    }

    /// The start lists whose structures cross the chunks of `list`, by starting chunk. Held from
    /// the reading back of their recorded state to the recording of the new one: the start cache,
    /// emptied meanwhile by another task, keeps them, and all of it is done on the same pieces.
    fn hold_starts_over(&self, list: &[(i32, i32)]) -> HashMap<(i32, i32), HeldStarts> {
        let mut out = HashMap::new();
        for p in list {
            let Some(structures) = self.map.get(p).and_then(|s| s.c.structures.as_ref()) else { continue };
            for q in rc_worldgen::structure_nbt::referenced_start_chunks(structures) {
                out.entry(q).or_insert_with(|| self.dg.structure_starts(q.0, q.1));
            }
        }
        out
    }

    /// Starting chunks, outside the decoration region of a chunk of `list`, of a spider corridor
    /// that crosses that chunk and whose spawner is placed, or not yet (`placed`).
    fn far_corridor_starts(&self, list: &[(i32, i32)], placed: bool) -> Vec<(i32, i32)> {
        let mut out: Vec<(i32, i32)> = Vec::new();
        for &p in list {
            let Some(structures) = self.map.get(&p).and_then(|s| s.c.structures.as_ref()) else { continue };
            for q in rc_worldgen::structure_nbt::referenced_start_chunks(structures) {
                let in_region = (q.0 - p.0).abs() <= 1 && (q.1 - p.1).abs() <= 1;
                if !in_region && !out.contains(&q) && self.dg.spider_corridor_over(q, p, placed) {
                    out.push(q);
                }
            }
        }
        out
    }

    /// Before the decoration of `todo`: the spider corridors that cross these chunks and whose
    /// starting chunk lies outside their region take back the spawner recorded there (proto-chunk
    /// held here or set aside, starts read from disk, otherwise the disk), as the game's corridor
    /// carries the flag of its starting chunk however far it is. Without it, a corridor half
    /// decorated before the world was closed would receive a second spawner. The region's own
    /// chunks are read back by the decoration.
    fn read_back_far_corridors(&self, todo: &[(i32, i32)]) {
        let mut on_disk = Vec::new();
        for q in self.far_corridor_starts(todo, false) {
            let slot = self.map.get(&q).or_else(|| match self.parked.get(&q) {
                Some(Parked::Proto(s)) => Some(s),
                _ => None,
            });
            match slot.and_then(|s| s.c.structures.as_ref()).or_else(|| self.saved_structures.get(&q)) {
                Some(s) => self.dg.restore_structures(q.0, q.1, s),
                None => on_disk.push(q),
            }
        }
        if on_disk.is_empty() {
            return;
        }
        for (q, root) in self.dim.load_raw("region", &on_disk) {
            let Some(mut root) = root else { continue };
            if crate::chunk::upgrade(&mut root, &self.dim.name, self.dim.generator.as_deref()).is_ok()
                && let Some(s) = root.get("structures")
            {
                self.dg.restore_structures(q.0, q.1, s);
            }
        }
    }

    /// After the decoration of `decorated`: the spawner placed in a spider corridor is recorded in
    /// its starting chunk when that one lies outside the region and is not full yet, for the
    /// corridor's next chunks to find it once the world is opened again. The proto-chunk takes it
    /// (read back from disk if it was evicted: the file then never depends on the evictions); a
    /// chunk nothing was generated in yet is written with its structure starts alone, as the game
    /// saves the chunks it only brought to that status.
    fn record_far_corridors(&mut self, decorated: &[(i32, i32)]) {
        for q in self.far_corridor_starts(decorated, true) {
            // Full: `send_pieces_placed_far_from_their_start`.
            if self.is_full(q) {
                continue;
            }
            self.load(&[q]);
            if let Some(s) = self.map.get_mut(&q) {
                s.dirty |= s.stage < Stage::Full && self.dg.refresh_placement_state(&mut s.c);
                continue;
            }
            if self.too_old.contains_key(&q) {
                continue;
            }
            if let Some(s) = self.saved_structures.get_mut(&q) {
                if !self.dg.refresh_structures(q.0, q.1, s) {
                    continue;
                }
            } else {
                // Something is on disk that is not ours to write over (empty status, unreadable).
                if self.dim.read_raw("region", &[q]).iter().any(|(_, root)| !matches!(root, Ok(None))) {
                    continue;
                }
                self.saved_structures.insert(q, self.dg.structures_nbt(q.0, q.1));
            }
            let structures = self.saved_structures[&q].clone();
            let root = crate::generation_nbt::structure_starts_proto(q, self.height.min_section(), 0, structures);
            let _ = self.out.send(Out::Proto(q, nbtio::encode_root(&root)));
        }
    }

    /// Chunk `p` is a proto-chunk of this thread (in its table or parked).
    fn holds_proto(&self, p: (i32, i32)) -> bool {
        match self.map.get(&p) {
            Some(s) => s.stage != Stage::Full,
            None => matches!(self.parked.get(&p), Some(Parked::Proto(_))),
        }
    }

    /// Sends the new light of the already returned neighbours of the batch's new chunks.
    fn send_relights(&self, relights: Vec<Relit>) {
        for (p, sky, block) in relights {
            let _ = self.out.send(Out::Relight(p, sky, block));
        }
    }

    /// Sends the batch's new full chunks, marked full and returned in the table.
    fn send_new_chunks(&mut self, fulls: Vec<(Chunk, Vec<Nbt>)>) {
        for (c, mut ents) in fulls {
            let mut populated = false;
            if let Some(s) = self.map.get_mut(&(c.x, c.z)) {
                populated = s.c.retro.as_ref().is_some_and(|retro| retro.reached == OldStep::Finished);
                s.stage = Stage::Full;
                s.disk_full = false;
                s.dirty = false;
                s.sent = self.seq;
                // The entities leave with the full chunk (entity storage).
                if self.without_copies {
                    ents = std::mem::take(&mut s.c.entities);
                } else {
                    s.c.entities.clear();
                }
            }
            self.made.insert((c.x, c.z));
            self.changed_since_eviction.push((c.x, c.z));
            if populated {
                let _ = self.out.send(Out::Populated((c.x, c.z)));
            }
            let _ = self.out.send(Out::Full(Box::new(c), ents));
        }
    }

    /// Writes the batch's phases (log on) and keeps them for the tests.
    fn log_batch(&mut self, clock: BatchClock, chunks: usize) {
        let Some((timing, at_seconds)) = clock.finish() else { return };
        eprintln!("{}", timing.line(at_seconds, self.seq, chunks, rayon::current_num_threads()));
        self.last_timing = Some(timing);
    }

    /// Proto-chunks of the table modified since their last send (never a full one).
    fn unwritten(&self) -> Vec<(i32, i32)> {
        self.map.iter().filter(|(_, s)| s.unwritten()).map(|(p, _)| *p).collect()
    }

    /// Encodes (in parallel) and sends to the server the proto-chunks `list`, marked sent at the
    /// current batch (their write acknowledgement follows this batch's `Out::Batch`).
    fn send_protos(&mut self, list: &[(i32, i32)]) {
        if list.is_empty() {
            return;
        }
        let conv = self.conv();
        let map = &self.map;
        let encoded: Vec<((i32, i32), Vec<u8>)> = list
            .par_iter()
            // One encoder per rayon task (not per thread): the size hint carries over within a task.
            .map_init(nbtio::RootEncoder::default, |encoder, p| {
                let s = &map[p];
                let status = if s.stage == Stage::Decorated { DECORATED } else { TERRAIN };
                (*p, encoder.encode(&conv.proto_nbt(&s.c, status, 0, &s.bes)))
            })
            .collect();
        drop(conv);
        for (p, bytes) in encoded {
            if let Some(s) = self.map.get_mut(&p) {
                s.dirty = false;
                s.sent = self.seq;
            }
            let _ = self.out.send(Out::Proto(p, bytes));
        }
    }

    /// Flush (save, closing, end of a generation without a server): a numbered batch without
    /// generation, which returns the proto-chunks not yet written; its `Out::Batch` makes the
    /// acknowledgement be set after them. No effect on the old path (all returned at every batch).
    pub(crate) fn flush(&mut self) {
        if !self.lazy {
            return;
        }
        let list = self.unwritten();
        if rc_data::env_flag!("RUSTCRAFT_GENLOG") {
            eprintln!("singleplayer: flush of {} proto-chunks", list.len());
        }
        if list.is_empty() {
            return;
        }
        self.seq += 1;
        self.send_protos(&list);
        let _ = self.out.send(Out::Batch(self.seq));
    }

    /// Puts back into the table the evicted chunks of `list` not yet covered by an acknowledgement.
    fn restore(&mut self, list: &[(i32, i32)]) {
        if self.parked.is_empty() {
            return;
        }
        for p in list {
            if self.map.contains_key(p) {
                continue;
            }
            let Some(k) = self.parked.remove(p) else { continue };
            let slot = match k {
                Parked::Proto(s) => s,
                Parked::Full { runs, min_y, height, sent } => {
                    let c = if self.without_copies {
                        chunk_from_runs(*p, &runs, min_y, height)
                    } else {
                        let mut c = DecoChunk::new(p.0, p.1, min_y, height);
                        unpack(&runs, &mut c.blocks);
                        c
                    };
                    Slot {
                        c: Box::new(c),
                        stage: Stage::Full,
                        disk_full: false,
                        dirty: false,
                        bes: Vec::new(),
                        sent,
                        terrain_references: None,
                    }
                }
            };
            self.map.insert(*p, slot);
            self.changed_since_eviction.push(*p);
            self.catch_up_server_changes(*p);
        }
    }
}

/// `RUSTCRAFT_OPT_FULLCACHE` (default: on, `0`: scans redone by each lighting):
/// column scans ([`rc_light::scan_column`]) kept for the whole batch.
fn full_cache() -> bool {
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    opt_switch(&C, "RUSTCRAFT_OPT_FULLCACHE", true)
}

/// Scans, in parallel, the columns of `list` that are present and not yet scanned.
fn scan_missing(
    scans: &mut HashMap<(i32, i32), rc_light::ColumnScan>,
    map: &HashMap<(i32, i32), Slot>,
    light: &rc_light::LightTables,
    height: i32,
    list: &[(i32, i32)],
) {
    let todo: Vec<(i32, i32)> = list.iter().copied().filter(|p| !scans.contains_key(p)).collect();
    let made: Vec<((i32, i32), rc_light::ColumnScan)> = todo
        .par_iter()
        .filter_map(|p| {
            let b = &map.get(p)?.c.blocks;
            (b.len() >= 256 * height as usize).then(|| (*p, rc_light::scan_column(light, b, height)))
        })
        .collect();
    scans.extend(made);
}

/// Lighting of the chunk `(x, z)` alone with the batch's scans.
fn light_alone(
    light: &rc_light::LightTables,
    map: &HashMap<(i32, i32), Slot>,
    scans: &HashMap<(i32, i32), rc_light::ColumnScan>,
    (x, z): (i32, i32),
    height: i32,
    has_sky: bool,
) -> rc_light::LightSheets {
    let around = |i: usize| (x + i as i32 % 3 - 1, z + i as i32 / 3 - 1);
    let cols: rc_light::Columns = std::array::from_fn(|i| map.get(&around(i)).map(|s| &s.c.blocks[..]));
    let scans_around: rc_light::Scans = std::array::from_fn(|i| scans.get(&around(i)));
    let out = rc_light::light_chunk_scanned(light, cols, scans_around, height, has_sky);
    #[cfg(test)]
    if !scans.is_empty() {
        check_against_lit_alone(light, map, (x, z), &out, height, has_sky);
    }
    out
}

/// Tests: the batch's lighting of chunk `(x, z)` equals the chunk lit alone without scans, so a
/// stale scan (blocks changed since) or a misplaced one fails any test that generates.
#[cfg(test)]
fn check_against_lit_alone(
    light: &rc_light::LightTables,
    map: &HashMap<(i32, i32), Slot>,
    (x, z): (i32, i32),
    sheets: &rc_light::LightSheets,
    height: i32,
    has_sky: bool,
) {
    let cols: rc_light::Columns =
        std::array::from_fn(|i| map.get(&(x + i as i32 % 3 - 1, z + i as i32 / 3 - 1)).map(|s| &s.c.blocks[..]));
    assert!(
        *sheets == rc_light::light_chunk(light, cols, height, has_sky),
        "light of chunk {x} {z}: batch lighting differs from the chunk lit alone without scans"
    );
}

impl Worker {
    /// Rereads from disk the chunks missing from memory (status `terrain` or higher), after those
    /// still waiting for their write.
    fn load(&mut self, list: &[(i32, i32)]) {
        self.restore(list);
        let terrain: Vec<(i32, i32)> = list.iter().copied().filter(|p| !self.map.contains_key(p)).collect();
        {
            let loaded = self.dim.read_raw("region", &terrain);
            let conv = self.conv();
            let dim = &self.dim;
            let read: Vec<DiskRead> = loaded.into_par_iter().map(|(p, raw)| read_for_generation(&conv, dim, p, raw)).collect();
            drop(conv);
            let mut incomplete = Vec::new();
            for DiskRead { pos: p, usable, saved_starts, converted, too_old, failed } in read {
                if let Some(why) = failed {
                    let _ = self.out.send(Out::FailedRead(p, why));
                }
                if let Some(later) = too_old {
                    if later {
                        // A file kept open on a drive that went away stays dead once the drive is back.
                        self.dim.region_files.forget(&self.dim.region_path("region", p));
                    }
                    self.too_old.insert(p, later);
                    continue;
                }
                // The disk gave it this time.
                self.too_old.remove(&p);
                let Some((c, rank, bes)) = usable else {
                    if let Some(s) = saved_starts {
                        self.saved_structures.insert(p, s);
                    }
                    continue;
                };
                // Old converted chunk (read under status `terrain`): band under y = 0
                // regenerated below, old blocks kept (rc-worldgen `retro_terrain`).
                let retro = rank < RANK_TERRAIN;
                if retro {
                    incomplete.push(p);
                }
                let stage = if rank >= RANK_FULL {
                    Stage::Full
                } else if rank >= RANK_FEATURES {
                    Stage::Decorated
                } else {
                    Stage::Terrain
                };
                if stage != Stage::Full && crate::mem_stats::enabled() {
                    crate::mem_stats::protos_read(1);
                }
                // Full chunk returned here then saved: always ours (relit with its neighbours).
                let disk_full = stage == Stage::Full && !self.made.contains(p);
                // A converted proto-chunk is written back converted (a full one is the server's:
                // never written from here, it stays evictable under the cap).
                let dirty = stage != Stage::Full && (retro || converted);
                self.map.insert(p, Slot { c: Box::new(c), stage, disk_full, dirty, bes, sent: 0, terrain_references: None });
                self.changed_since_eviction.push(p);
                // The disk holds the server's last save, not the changes made since.
                self.catch_up_server_changes(p);
            }
            self.complete_old_chunks(&incomplete);
        }
    }

    /// Decorates the given chunks (at status `terrain`, neighbours ready), class by class.
    fn decorate(&mut self, todo: &[(i32, i32)], clock: &mut BatchClock) {
        let groups: Vec<Vec<(i32, i32)>> = match &self.order {
            DecorOrder::Sequential => todo.iter().rev().map(|&p| vec![p]).collect(),
            DecorOrder::Known(list) => {
                let ranks: HashMap<(i32, i32), usize> = list.iter().enumerate().map(|(i, &p)| (p, i)).collect();
                let mut sorted = todo.to_vec();
                sorted.sort_by_key(|p| ranks.get(p).copied().unwrap_or(usize::MAX));
                sorted.into_iter().map(|p| vec![p]).collect()
            }
            o => {
                let mut classes: Vec<i32> = (0..9).collect();
                if *o == DecorOrder::ClassesReversed {
                    classes.reverse();
                }
                classes
                    .into_iter()
                    .map(|class| {
                        todo.iter()
                            .copied()
                            .filter(|&(x, z)| (x.rem_euclid(3) + 3 * z.rem_euclid(3)) == class)
                            .collect()
                    })
                    .collect()
            }
        };
        for centers in groups {
            if centers.is_empty() {
                continue;
            }
            let group_started = clock.now();
            let mut jobs: Vec<Job> = centers
                .iter()
                .map(|&(x, z)| {
                    let v = (0..9)
                        .map(|i| {
                            let p = (x + i % 3 - 1, z + i / 3 - 1);
                            std::mem::replace(&mut self.map.get_mut(&p).expect("terrain ready").c, placeholder())
                        })
                        .collect();
                    // Taken: a chunk is decorated once, its references are not needed after.
                    let terrain_references = self.map.get_mut(&(x, z)).and_then(|s| s.terrain_references.take());
                    ((x, z), v, terrain_references)
                })
                .collect();
            let g = &self.dg;
            let stats: Vec<_> = jobs
                .par_iter_mut()
                .map(|(_, v, terrain_references)| {
                    let mut it = v.iter_mut();
                    let refs: [&mut DecoChunk; 9] = std::array::from_fn(|_| &mut **it.next().expect("9 chunks"));
                    g.decorate_reusing(refs, terrain_references.as_ref()).missing
                })
                .collect();
            for m in stats {
                for (k, v) in m {
                    *self.missing.entry(k).or_insert(0) += v;
                }
            }
            for ((x, z), v, _) in jobs {
                for (i, c) in v.into_iter().enumerate() {
                    let p = (x + i as i32 % 3 - 1, z + i as i32 / 3 - 1);
                    let s = self.map.get_mut(&p).expect("slot");
                    s.c = c;
                    s.dirty = true;
                }
                if let Some(s) = self.map.get_mut(&(x, z)) {
                    s.stage = s.stage.max(Stage::Decorated);
                }
            }
            clock.decoration_group(group_started, centers.len());
        }
    }

    /// Eviction: full chunks surrounded by full ones over two rings, then, beyond `KEEP`, the
    /// farthest from the current batch. An evicted one whose latest version is not yet on disk
    /// (server write not acknowledged) is set aside in `parked`, reread from there and not from disk.
    fn evict(&mut self, near: (i32, i32)) {
        // Set aside, now on disk: proto-chunk written, full one saved.
        let written = self.written.load(Ordering::Acquire);
        let saved = self.saved.load(Ordering::Acquire);
        self.parked.retain(|_, k| match k {
            Parked::Proto(s) => s.sent > written,
            Parked::Full { sent, .. } => *sent > saved,
        });
        self.forget_saved_server_changes();
        // Evictable without overlay: full ones within two chunks (a relit neighbour then has no
        // upcoming neighbour). A full chunk returned here counts wherever it is: the result depends on neither the
        // cap nor the saves.
        let done =
            if self.incremental_eviction { self.surrounded_near_changes() } else { self.surrounded_everywhere() };
        #[cfg(test)]
        if self.incremental_eviction && self.check_new_paths {
            let (mut near_changes, mut everywhere) = (done.clone(), self.surrounded_everywhere());
            near_changes.sort_unstable();
            everywhere.sort_unstable();
            assert_eq!(near_changes, everywhere, "incremental eviction missed or added surrounded chunks");
        }
        #[cfg(test)]
        {
            self.evicted_surrounded += done.len();
        }
        self.changed_since_eviction.clear();
        for p in done {
            self.map.remove(&p);
            self.parked.remove(&p);
        }
        if self.map.len() > self.keep {
            // Lazy write: a proto-chunk not yet written is evicted too, written at that
            // moment (old path: all written per batch, this filter removed nothing).
            let lazy = self.lazy;
            let mut v: Vec<((i32, i32), i64)> = self
                .map
                .iter()
                .filter(|(_, s)| !s.dirty || (lazy && s.unwritten()))
                .map(|(&(x, z), _)| {
                    let (dx, dz) = (i64::from(x - near.0), i64::from(z - near.1));
                    ((x, z), dx * dx + dz * dz)
                })
                .collect();
            let drop_n = self.map.len() - self.keep;
            #[cfg(test)]
            let farthest_by_full_sort = self.check_new_paths.then(|| {
                let mut d: Vec<i64> = v.iter().map(|e| e.1).collect();
                d.sort_unstable_by_key(|&d| std::cmp::Reverse(d));
                d.truncate(drop_n);
                d
            });
            if self.incremental_eviction && drop_n < v.len() {
                // Only the `drop_n` farthest leave: a partition finds them, and only they are sorted,
                // farthest first as before (ties in no set order, as before: the table's hash order).
                v.select_nth_unstable_by_key(drop_n, |e| std::cmp::Reverse(e.1));
                v.truncate(drop_n);
            }
            v.sort_by_key(|e| std::cmp::Reverse(e.1));
            v.truncate(drop_n);
            #[cfg(test)]
            if let Some(farthest) = farthest_by_full_sort {
                assert!(v.iter().map(|e| e.1).eq(farthest), "eviction under the cap did not take the farthest");
            }
            let todo: Vec<(i32, i32)> =
                v.iter().map(|e| e.0).filter(|p| self.map.get(p).is_some_and(Slot::unwritten)).collect();
            self.send_protos(&todo);
            for (p, _) in v {
                let Some(s) = self.map.remove(&p) else { continue };
                if s.stage == Stage::Full && !s.disk_full {
                    // Returned to the server: on disk at its next save only.
                    if s.sent > saved {
                        let (min_y, height) = (s.c.min_y, s.c.height);
                        self.parked.insert(p, Parked::Full { runs: pack(&s.c.blocks), min_y, height, sent: s.sent });
                    }
                } else if s.sent > written {
                    self.parked.insert(p, Parked::Proto(s));
                }
            }
        }
    }

    /// Full: in the table at status full, or returned by this thread (wherever it is now).
    fn is_full(&self, p: (i32, i32)) -> bool {
        self.map.get(&p).is_some_and(|s| s.stage == Stage::Full) || self.made.contains(p)
    }

    /// Every chunk of the 5 × 5 around `(x, z)` is full.
    fn surrounded_by_full(&self, (x, z): (i32, i32)) -> bool {
        (-2..=2).all(|dz| (-2..=2).all(|dx| self.is_full((x + dx, z + dz))))
    }

    /// Chunks of the table and full chunks set aside that are surrounded by full ones (old path:
    /// every one tested at every batch).
    fn surrounded_everywhere(&self) -> Vec<(i32, i32)> {
        let parked_full = self.parked.iter().filter(|(_, k)| matches!(k, Parked::Full { .. })).map(|(p, _)| p);
        self.map.keys().chain(parked_full).copied().filter(|&p| self.surrounded_by_full(p)).collect()
    }

    /// [`Self::surrounded_everywhere`] tested only around the positions put into the table or made
    /// full since the last eviction, those still full: a chunk that was not surrounded then can only
    /// be now if one of its 5 × 5 became full, and one that came into the table is among them.
    fn surrounded_near_changes(&self) -> Vec<(i32, i32)> {
        let mut tested = HashSet::new();
        let mut out = Vec::new();
        for &(x, z) in self.changed_since_eviction.iter().filter(|&&q| self.is_full(q)) {
            for dz in -2..=2 {
                for dx in -2..=2 {
                    let p = (x + dx, z + dz);
                    let held = self.map.contains_key(&p) || matches!(self.parked.get(&p), Some(Parked::Full { .. }));
                    if held && tested.insert(p) && self.surrounded_by_full(p) {
                        out.push(p);
                    }
                }
            }
        }
        out
    }
}

/// Chunk reread from disk: content, status rank, block entities.
type Read = (DecoChunk, u8, Vec<Nbt>);
/// Region of a decoration: center, its 9 chunks taken out of the table, and the structure
/// references kept from the terrain of the center.
type Job = ((i32, i32), Vec<Box<DecoChunk>>, Option<TerrainReferences>);

fn placeholder() -> Box<DecoChunk> {
    Box::new(DecoChunk::new(0, 0, 0, 0))
}

/// Generation without a thread (verification, tools): makes `targets` full in a single batch, in the
/// world `world` (settings read from its `world_gen_settings.dat`, height of the dimension's type
/// among the game's, without data packs); returns the full chunks and the proto-chunks
/// (uncompressed NBT) that would be written.
#[allow(clippy::type_complexity)]
pub fn generate_now(
    data: Arc<VersionData>,
    world: &Path,
    dimension: &str,
    biome_registry: Vec<String>,
    targets: &[(i32, i32)],
    order: DecorOrder,
) -> Result<(Vec<Chunk>, Vec<((i32, i32), Vec<u8>)>), String> {
    let (spec, seed, ty) = read_dimension(world, dimension).ok_or("world_gen_settings.dat unreadable")?;
    let height = crate::dimension_height(&data, &ty);
    let (tx, rx) = crossbeam_channel::unbounded();
    let setup = Setup {
        data,
        world: world.to_owned(),
        dimension: dimension.to_owned(),
        height,
        biome_registry,
        spec,
        seed,
        dimension_type: ty,
        packs: Default::default(),
    };
    let mut w = Worker::new(setup, tx)?;
    w.order = order;
    w.process(targets);
    w.flush();
    if !w.missing.is_empty() {
        eprintln!("singleplayer: features not reproduced: {:?}", w.missing);
    }
    drop(w);
    let (mut full, mut protos) = (Vec::new(), Vec::new());
    for o in rx.try_iter() {
        match o {
            Out::Full(c, _) => full.push(*c),
            Out::Relight(p, sky, block) => {
                if let Some(c) = full.iter_mut().find(|c: &&mut Chunk| (c.x, c.z) == p) {
                    c.sky = sky;
                    c.block = block;
                }
            }
            Out::Proto(p, n) => protos.push((p, n)),
            Out::PlacedPieces(p, pieces) => {
                if let Some(c) = full.iter_mut().find(|c: &&mut Chunk| (c.x, c.z) == p) {
                    write_placed_pieces(c, &pieces);
                }
            }
            Out::Disabled(e) => return Err(e),
            Out::Batch(_)
            | Out::ChangesApplied(_)
            | Out::Refused(..)
            | Out::FailedRead(..)
            | Out::Populated(_)
            | Out::OldHeights(_) => {}
        }
    }
    Ok((full, protos))
}

/// Pieces placed after full chunk `c` left the generation thread (`Out::PlacedPieces`), written
/// into its `structures` compound without marking it to save: like the game, whose starting chunk
/// holds the live start and writes its state whenever that chunk is next saved.
pub(crate) fn write_placed_pieces(c: &mut Chunk, pieces: &[rc_worldgen::structure_nbt::PlacedPiece]) {
    if let Some(structures) = crate::nbtio::get_mut(&mut c.root, "structures") {
        rc_worldgen::structure_nbt::write_placed_pieces(structures, pieces);
    }
}

/// [`start_for`] before the registries are loaded: the biome registry is sent on the returned
/// channel once they are (the thread only needs it after its generator is ready).
pub(crate) fn start_before_registries(
    data: &Arc<VersionData>,
    world: &Path,
    wgs: &crate::dims::GenSettings,
    dimension: &str,
    height: Height,
) -> Option<(Gen, Sender<Vec<String>>)> {
    let (biomes, late_biomes) = crossbeam_channel::bounded(1);
    let setup = setup_for(data, world, wgs, dimension, height, Vec::new())?;
    Some((Gen::start_with(setup, Some(late_biomes))?, biomes))
}

/// Generation thread of the open dimension, if the world describes its generator. `height`: the
/// world's own (its chunks go into it as they are), [`crate::dims::GenSettings::height`].
pub(crate) fn start_for(
    data: &Arc<VersionData>,
    world: &Path,
    wgs: &crate::dims::GenSettings,
    dimension: &str,
    height: Height,
    regs: &crate::registries::Registries,
) -> Option<Gen> {
    let biomes = regs.entries("minecraft:worldgen/biome").to_vec();
    Gen::start(setup_for(data, world, wgs, dimension, height, biomes)?)
}

/// What the generation thread of `dimension` needs, from the world's settings `wgs` (its data
/// packs included).
pub(crate) fn setup_for(
    data: &Arc<VersionData>,
    world: &Path,
    wgs: &crate::dims::GenSettings,
    dimension: &str,
    height: Height,
    biome_registry: Vec<String>,
) -> Option<Setup> {
    let (spec, seed) = wgs.spec(dimension)?;
    Some(Setup {
        data: data.clone(),
        world: world.to_owned(),
        dimension: dimension.to_owned(),
        height,
        biome_registry,
        spec,
        seed,
        dimension_type: wgs.dimension_type(dimension).to_owned(),
        packs: wgs.packs.clone(),
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: an output sent to that channel right after `poll_gen`'s first read (the generation
    /// thread answering in between).
    pub(crate) static LATE_OUTPUT: std::cell::Cell<Option<(Sender<Out>, Out)>> = const { std::cell::Cell::new(None) };
}

impl crate::server::Server {
    /// Outputs of the generation thread: full chunks put in place (sent through the queue),
    /// proto-chunks written.
    pub(crate) fn poll_gen(&mut self) {
        self.send_block_changes_to_generator();
        // First output joins the relight on the light thread: it replaces whole layers, sends
        // light at once and drops queued `light_update`s.
        let first = match &self.generator {
            Some(g) => g.rx.try_recv().ok(),
            None => return,
        };
        #[cfg(test)]
        if let Some((tx, o)) = LATE_OUTPUT.take() {
            let _ = tx.send(o);
        }
        if first.is_some() {
            self.join_light(crate::light_async::Site::Generator);
        }
        let Some(g) = &mut self.generator else { return };
        let mut next = first;
        let mut protos = Vec::new();
        let mut disabled = None;
        let mut arrived: Vec<((i32, i32), Vec<Nbt>)> = Vec::new();
        let mut relit: Vec<Relit> = Vec::new();
        // Chunks that fill a place left empty because the disk had failed.
        let mut late: Vec<(i32, i32)> = Vec::new();
        // Changes the light taken below lacks: they reached the thread after it computed it.
        let mut missed_changes: Vec<[i32; 3]> = Vec::new();
        // The channel is read again only after that join: an output that arrives once the first
        // read found it empty waits for the next poll (read now, it would meet the lot unjoined).
        while let Some(o) = next.take() {
            match o {
                Out::Full(c, ents) => {
                    let p = (c.x, c.z);
                    g.block_changes.sent_not_applied_around(p, &mut missed_changes);
                    g.pending.remove(&p);
                    self.chunks.insert(p, Some(c));
                    if self.unread.settled(p, self.tick) {
                        late.push(p);
                    }
                    arrived.push((p, ents));
                }
                Out::Relight(p, sky, block) => {
                    g.block_changes.sent_not_applied_around(p, &mut missed_changes);
                    relit.push((p, sky, block));
                }
                Out::ChangesApplied(n) => g.block_changes.thread_applied(n),
                Out::Proto(p, nbt) => protos.push((p, nbt)),
                // A starting chunk this server holds takes the state of its far pieces.
                Out::PlacedPieces(p, pieces) => {
                    if let Some(Some(c)) = self.chunks.get_mut(&p) {
                        write_placed_pieces(c, &pieces);
                    }
                }
                Out::Disabled(e) => disabled = Some(e),
                Out::Refused(p, later) => {
                    g.pending.remove(&p);
                    let told = later && self.unread.generation_refused(p, self.tick);
                    if !later {
                        self.unread.refused.remove(&p);
                    }
                    if !told {
                        eprintln!("singleplayer: chunk {p:?} not generated: next to a chunk that cannot be read here");
                    }
                }
                Out::FailedRead(p, why) => {
                    self.dim.failed_reads.note_read(self.dim.region_path("region", p), p, why, true);
                }
                Out::Populated(p) => {
                    g.populated.insert(p);
                }
                Out::OldHeights(list) => {
                    for (p, heights) in list {
                        if let Some(Some(c)) = self.chunks.get_mut(&p) {
                            write_old_heights(c, &heights);
                        }
                    }
                }
                Out::Batch(s) => g.seen = g.seen.max(s),
            }
            next = g.rx.try_recv().ok();
        }
        // Acknowledgement of the proto-chunks received, set after their writes in the queue.
        let ack = (g.seen > g.acked).then(|| {
            g.acked = g.seen;
            crate::save::Job::Ack(g.written.clone(), g.seen)
        });
        // References of the exploration maps set during the session (cmds_locate).
        for (p, _) in &arrived {
            self.apply_structure_refs(*p);
        }
        if crate::mem_stats::enabled() {
            protos.iter().for_each(|(p, _)| crate::mem_stats::proto_written(*p));
            arrived.iter().for_each(|(p, _)| crate::mem_stats::full_arrived(*p));
        }
        self.gen_arrived(arrived, relit, missed_changes);
        self.send_again(&late);
        if !protos.is_empty() || ack.is_some() {
            let dir = self.dim.region_dir();
            let jobs = protos
                .into_iter()
                .map(|((cx, cz), nbt)| crate::save::Job::Chunk {
                    path: dir.join(crate::region::region_name(cx, cz)),
                    cx,
                    cz,
                    nbt: self.patch_proto_refs((cx, cz), nbt),
                })
                .chain(ack)
                .collect();
            self.writer.get_or_insert_with(crate::save::Writer::new).send(jobs);
        }
        if let Some(e) = disabled {
            eprintln!("singleplayer: generation impossible: {e}");
            self.forget_generator();
        }
    }

    /// Block changes since the last call sent to the generation thread, for the chunks it may still
    /// read (`generation_block_changes.rs`).
    pub(crate) fn send_block_changes_to_generator(&mut self) {
        let Some(g) = &mut self.generator else { return };
        g.send_block_changes(&self.chunks);
    }

    /// Changes that reached the generation thread after it computed the light just taken: relit
    /// over it like the changes of a tick, in the order they were made. Each one counts as touching
    /// the sky: the state it replaced is no longer known here.
    fn relight_changes_the_generator_missed(&mut self, mut positions: Vec<[i32; 3]>) {
        if positions.is_empty() {
            return;
        }
        let mut met = HashSet::new();
        positions.retain(|p| met.insert(*p));
        if let Some(g) = &mut self.generator {
            g.block_changes.relit_by_server += positions.len() as u64;
        }
        if rc_data::env_flag!("RUSTCRAFT_GENLOG") {
            eprintln!("singleplayer: {} block changes relit after the generator's light", positions.len());
        }
        self.relight_flush(&positions, &positions);
        if Self::blocks_sent_at_tick_end() {
            // Former order (switch): this light left at once, before the light of the chunks taken
            // from the generator, instead of waiting for the next broadcast. Every tick of that
            // order ends with its broadcast, so the queue holds only what was just computed.
            self.send_queued_light_now();
        }
    }

    /// The `light_update`s waiting for the next broadcast leave now, like the broadcast sends them.
    fn send_queued_light_now(&mut self) {
        let mut queued = std::mem::take(&mut self.pending_light_updates);
        for e in queued.drain(..) {
            self.send_light_update(e);
        }
        self.pending_light_updates = queued;
    }

    /// Generated chunks arrived: fluid ticks resumed, structure entities adopted;
    /// neighbours already there: new light, then the changes it lacks relit (`missed`, see
    /// `relight_changes_the_generator_missed`), then returned to the client if it has them.
    pub(crate) fn gen_arrived(
        &mut self,
        arrived: Vec<((i32, i32), Vec<Nbt>)>,
        relit: Vec<Relit>,
        missed: Vec<[i32; 3]>,
    ) {
        let positions: Vec<(i32, i32)> = arrived.iter().map(|(p, _)| *p).collect();
        for (p, ents) in arrived {
            self.import_chunk_ticks(p);
            // "Spawns" step of a new chunk: biome animals.
            if !self.generator.as_mut().is_some_and(|g| g.populated.remove(&p)) {
                self.spawn_original_mobs(p);
            }
            // Elytra frame of the End ships... (the upcoming adoption makes it, if there is one).
            if self.deco.adopted.contains(&p) {
                ents.iter().for_each(|e| self.structure_frame_sound(e));
            }
            self.adopt_entities_beside(p, ents);
        }
        let mut to_client = Vec::new();
        for (p, sky, block) in relit {
            let Some(Some(c)) = self.chunks.get_mut(&p) else { continue };
            c.sky = sky;
            c.block = block;
            c.dirty = true;
            to_client.push(p);
        }
        // Before the new light leaves: the client never sees the light of blocks that are gone.
        self.relight_changes_the_generator_missed(missed);
        self.light_unlit_chunks(&positions);
        for p in to_client {
            // To every player holding the chunk, border or not: this light corrects the one that
            // left with the chunk, which no client can work out from the blocks.
            self.send_whole_light(p);
        }
    }

    /// Save (lazy write): the current batch finishes, then the proto-chunks not yet
    /// written are picked up and put in the write queue, before the rest of the save
    /// (`level.dat`, synchronization). `wait` false (automatic save, pause), by default:
    /// requested only, written at the next pickup (`RUSTCRAFT_OPT_PROTO_FLUSH_ASYNC=0`: awaited).
    pub(crate) fn flush_gen(&mut self, wait: bool) {
        let Some(done) = self.generator.as_ref().and_then(Gen::flush) else { return };
        if !wait && proto_flush_async() {
            #[cfg(test)]
            TEST_ASYNC_FLUSH_DONE.with(|d| *d.borrow_mut() = Some(done));
            return;
        }
        let t = std::time::Instant::now();
        let _ = done.recv();
        self.poll_gen();
        if rc_data::env_flag!("RUSTCRAFT_GENLOG") {
            eprintln!("singleplayer: proto-chunk flush waited {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Closing: the thread ends (`Gen::stop`), its outputs are taken before the final save.
    pub(crate) fn stop_gen(&mut self) {
        if let Some(g) = &mut self.generator {
            g.stop();
        }
        self.poll_gen();
        self.forget_generator();
    }
}

/// Chunk reread from disk for the generation.
struct DiskRead {
    pos: (i32, i32),
    /// The chunk at status `terrain` or higher, usable here.
    usable: Option<Read>,
    /// Starts of a "structure_starts" proto-chunk, carried over when it is generated.
    saved_starts: Option<Nbt>,
    /// Converted from an older data version: to be written back.
    converted: bool,
    /// Older than the conversion covers, newer than this program and not readable by it, or not
    /// given though it may be sound: never generated over nor written. Whether a later read may
    /// give it.
    too_old: Option<bool>,
    /// Why it could not be read, when that is told to the host: also when it is made again.
    failed: Option<String>,
}

/// Reads disk chunk `pos` of `dim`, converted first when older.
fn read_for_generation(conv: &Conv<'_>, dim: &Dimension, pos: (i32, i32), raw: crate::world::RawRead) -> DiskRead {
    let mut read = DiskRead { pos, usable: None, saved_starts: None, converted: false, too_old: None, failed: None };
    let mut root = match raw {
        Ok(Some(root)) => root,
        Ok(None) => return read,
        Err(why) => {
            read.too_old = why.may_be_sound().then(|| why.may_pass());
            read.failed = (!why.counts_as_absent()).then(|| why.to_string());
            return read;
        }
    };
    match dim.upgrade_chunk(pos, &mut root) {
        Ok(converted) => {
            read.converted = converted;
            read.usable = conv.from_nbt(&root).filter(|(c, _, _)| (c.cx, c.cz) == pos);
            if read.usable.is_none() && !crate::chunk::sections_are_readable(&mut root, dim.height) {
                read.failed = Some("damaged section".into());
            } else {
                read.saved_starts = saved_starts_proto(&root);
            }
        }
        Err(crate::chunk::Skip::Corrupt(why)) => read.failed = Some(why),
        Err(crate::chunk::Skip::BesideUnread(why)) => {
            read.too_old = Some(why.may_pass());
            read.failed = Some(why.to_string());
            return read;
        }
        Err(_) => {
            read.too_old = Some(false);
            return read;
        }
    }
    // Not usable: made again, unless a newer version wrote it and there is more to it than an
    // unfinished generation.
    let kept = read.usable.is_none() && of_a_newer_version(&root) && !crate::generation_nbt::before_terrain(&root);
    read.too_old = kept.then_some(false);
    read
}

fn of_a_newer_version(root: &Nbt) -> bool {
    crate::nbtio::int(root, "DataVersion").is_some_and(|v| v > i64::from(crate::chunk::DATA_VERSION))
}

/// Structure starts recorded for a "structure_starts" proto-chunk (neither terrain nor converted
/// old chunk): the game rereads it and continues it without recomputing them, references included.
/// A proto saved at `structure_starts` itself has not run its reference step yet: its (empty)
/// `References` are left out, for the generator to compute them as the game does.
fn saved_starts_proto(root: &Nbt) -> Option<Nbt> {
    let rank = crate::generation_nbt::status_rank(root.get("status")?.as_str()?)?;
    if !(1..RANK_TERRAIN).contains(&rank) || crate::generation_nbt::is_below_zero(root) {
        return None;
    }
    let mut s = root.get("structures").filter(|s| s.get("starts").is_some()).cloned()?;
    if rank == 1
        && let Nbt::Compound(fields) = &mut s
    {
        fields.retain(|(k, _)| k != "References");
    }
    Some(s)
}

#[cfg(test)]
#[path = "generation_tests.rs"]
mod inflight_tests;

#[cfg(test)]
#[path = "generation_old_chunks_tests.rs"]
mod old_chunks_tests;

#[cfg(test)]
#[path = "generation_unknown_chunks_tests.rs"]
mod unknown_chunks_tests;

#[cfg(test)]
#[path = "generation_server_changes_tests.rs"]
mod server_changes_tests;

#[cfg(test)]
#[path = "generation_far_pieces_tests.rs"]
mod far_pieces_tests; // a stronghold corridor placed after its starting chunk left as a full chunk

#[cfg(test)]
#[path = "generation_far_corridors_tests.rs"]
mod far_corridors_tests; // a spider corridor crossed by a restart, far from its starting chunk

#[cfg(test)]
#[path = "generation_emptied_starts_tests.rs"]
mod emptied_starts_tests; // the same corridor while the start cache empties

#[cfg(test)]
mod saved_starts_tests {
    use super::*;

    fn proto(status: &str, retro: bool) -> Nbt {
        let mut f = vec![
            ("status".to_owned(), Nbt::String(status.into())),
            (
                "structures".to_owned(),
                Nbt::Compound(vec![("starts".into(), Nbt::Compound(vec![("a".into(), Nbt::Int(1))]))]),
            ),
        ];
        if retro {
            f.push(("retrogen".into(), crate::old_world_tests::below_zero_retrogen("minecraft:full")));
        }
        Nbt::Compound(f)
    }

    /// A "structure_starts" proto keeps its starts (map references included);
    /// neither an empty chunk, nor a converted chunk, nor a terrain chunk carries any over.
    #[test]
    fn only_structure_starts_protos_carry_their_starts() {
        assert!(saved_starts_proto(&proto("minecraft:structure_starts", false)).is_some());
        assert!(saved_starts_proto(&proto("minecraft:empty", false)).is_none());
        assert!(saved_starts_proto(&proto("minecraft:structure_starts", true)).is_none());
        assert!(saved_starts_proto(&proto("minecraft:terrain", false)).is_none());
    }

    /// A proto saved at `structure_starts` hands over its starts without its (not yet computed)
    /// references; one saved after its reference step keeps them.
    #[test]
    fn references_left_out_before_their_step() {
        let with_refs = |status: &str| {
            let Nbt::Compound(mut f) = proto(status, false) else { unreachable!() };
            if let Some((_, Nbt::Compound(s))) = f.iter_mut().find(|(k, _)| k == "structures") {
                s.push(("References".into(), Nbt::Compound(Vec::new())));
            }
            Nbt::Compound(f)
        };
        let starts = saved_starts_proto(&with_refs("minecraft:structure_starts")).unwrap();
        assert!(starts.get("References").is_none() && starts.get("starts").is_some());
        let refs = saved_starts_proto(&with_refs("minecraft:structure_references")).unwrap();
        assert!(refs.get("References").is_some());
    }
}

#[cfg(test)]
mod around_tests {
    use super::{around_hashed, around_on_bitmap};

    /// Lists shaped like the batches (compact squares, a strip, an L, repeated positions, a
    /// lone chunk far out) and drawn at random (spread ones fall back to the hash set).
    fn lists() -> Vec<Vec<(i32, i32)>> {
        let mut out: Vec<Vec<(i32, i32)>> = vec![
            (0..5).flat_map(|x| (0..5).map(move |z| (x, z))).collect(),
            (-30..-10).map(|x| (x, 7)).collect(),
            (0..6).map(|x| (x, 0)).chain((0..6).map(|z| (0, z))).collect(),
            vec![(3, 3), (3, 3), (4, 3), (3, 3)],
            vec![(-1_000_000, 999_999)],
        ];
        let mut s = 0x5EED_u64;
        let mut draw = |span: i32| {
            s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((s >> 33) % span as u64) as i32 - span / 2
        };
        for n in [3, 24, 81] {
            for span in [8, 40, 4000] {
                out.push((0..n).map(|_| (draw(span), draw(span))).collect());
            }
        }
        out
    }

    /// Same positions in the same order as the hash set, wherever the bitmap is used.
    #[test]
    fn around_on_bitmap_matches_hash_set() {
        let mut used = 0;
        for list in lists() {
            if let Some(v) = around_on_bitmap(&list) {
                used += 1;
                assert_eq!(v, around_hashed(&list), "list {list:?}");
            }
        }
        assert!(used >= 8, "bitmap used on {used} lists only");
    }

    /// The comparison sees a position dropped or two swapped.
    #[test]
    fn around_comparison_catches_sabotage() {
        let list: Vec<(i32, i32)> = (0..5).flat_map(|x| (0..5).map(move |z| (x, z))).collect();
        let good = around_on_bitmap(&list).expect("compact list");
        let mut dropped = good.clone();
        dropped.pop();
        let mut swapped = good.clone();
        swapped.swap(0, 1);
        assert_ne!(dropped, around_hashed(&list));
        assert_ne!(swapped, around_hashed(&list));
    }
}
