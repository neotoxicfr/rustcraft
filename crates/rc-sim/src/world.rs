//! Folder of a world and its dimensions (`anvil-world.md` § 0): chunk loading in
//! batches, regions read in parallel on the pool.

use hashbrown::HashMap;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rc_data::VersionData;
use rc_proto::nbt::Nbt;

use crate::chunk::{self, Chunk, Glance, Height, Skip};
use crate::region::{
    ReadPlan, RegionFile, SharedRegion, SharedRegions, Unreadable, if_there, local_index, region_name,
};
use crate::states::States;
use crate::storage_alerts::FailedChunks;

/// How a dimension reads its region folders (`RUSTCRAFT_OPT_REGION_*`, each read once; tests
/// build their own).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LoadPlan {
    pub read: ReadPlan,
    /// Each region file opened once per load and shared by its tasks, instead of reopened by
    /// every task (`RUSTCRAFT_OPT_REGION_SHARED_HANDLE`).
    pub shared_handle: bool,
    /// Those files kept open by the dimension from one load to the next
    /// (`RUSTCRAFT_OPT_REGION_HANDLE_CACHE`, only with `shared_handle`).
    pub handle_cache: bool,
    /// Short lists read by the calling thread and a few helpers of its own instead of the shared
    /// pool, where they wait behind chunk generation; nothing handed to anyone when no region file
    /// exists; the three folders read together (`RUSTCRAFT_OPT_READS_OFF_POOL`, only with
    /// `shared_handle`).
    pub off_pool: bool,
}

impl LoadPlan {
    /// The old path: every task opens its region file, old read.
    #[cfg(test)]
    pub(crate) const OLD: LoadPlan =
        LoadPlan { read: ReadPlan::OLD, shared_handle: false, handle_cache: false, off_pool: false };

    pub(crate) fn from_switches() -> LoadPlan {
        LoadPlan {
            read: ReadPlan::from_switches(),
            shared_handle: rc_data::opt_switch!("RUSTCRAFT_OPT_REGION_SHARED_HANDLE"),
            handle_cache: rc_data::opt_switch!("RUSTCRAFT_OPT_REGION_HANDLE_CACHE"),
            off_pool: rc_data::opt_switch!("RUSTCRAFT_OPT_READS_OFF_POOL"),
        }
    }
}

/// Longest list always kept off the shared pool: a step across a chunk corner brings about 130
/// chunks into the largest view.
const SHORT_LIST: usize = 160;
/// Chunks read by one job off the pool: a single region is shared between the threads too.
const CHUNKS_PER_JOB: usize = 4;

/// Threads of a read kept off the pool, the calling one included: half the logical cores, at most
/// four. The helpers run at normal priority, above the pool: more of them would take the cores the
/// frames need.
fn own_threads() -> usize {
    (crate::helper_pool::logical_cores() / 2).clamp(1, 4)
}

/// Region file opened for reading: `None` when there is none, an error when it does not open.
type Opened<T> = Result<Option<T>, Unreadable>;

/// Region files opened for one load, by region coordinates.
type OpenRegions = HashMap<(i32, i32), Opened<std::sync::Arc<SharedRegion>>>;

/// Outcome of loading a chunk.
#[derive(Debug)]
pub enum Load {
    Absent,
    /// Present but not loadable (status, version, corruption).
    Skipped(Skip),
    Unreadable(Unreadable),
    Loaded(Box<Chunk>),
}

impl Load {
    /// New terrain is made there, like the game, and saved over what the disk held: nothing was
    /// saved, the generation was not finished, or the data is damaged. Never over a chunk too old to
    /// convert or that may be sound; the generation refuses those of a newer version by itself.
    pub(crate) fn is_made_again(&self) -> bool {
        match self {
            Load::Absent | Load::Skipped(Skip::NotFull(_) | Skip::Corrupt(_)) => true,
            Load::Unreadable(e) => !e.may_be_sound(),
            Load::Skipped(Skip::OldVersion(_)) | Load::Loaded(_) => false,
        }
    }
}

/// What a world saves of one chunk, in its three region folders.
pub(crate) struct Saved {
    pub(crate) chunk: Load,
    pub(crate) entities: RawRead,
    pub(crate) poi: RawRead,
}

/// Raw compound of a chunk of one region folder: `None` when nothing is saved there.
pub(crate) type RawRead = Result<Option<Nbt>, Unreadable>;

/// What [`Dimension::read_maybe_old`] finds at the place of a chunk.
pub(crate) enum Seen {
    /// Nothing, or a chunk not begun.
    Nothing,
    /// A chunk of this version, without any structure start.
    WithoutStarts,
    /// A chunk an older version may have made, or that holds structure starts.
    Chunk(Nbt),
}

#[derive(Clone)]
pub struct Dimension {
    /// `minecraft:overworld`…
    pub name: String,
    pub dir: PathBuf,
    pub height: Height,
    /// Type of its chunk generator (`minecraft:noise`…), told to the conversion of its old chunks;
    /// `None` when the world's settings say nothing of it.
    pub(crate) generator: Option<String>,
    /// Flags of the dimension type (data extracted from the game, immutable), read at first
    /// use instead of a name lookup at each call (`RUSTCRAFT_OPT_SIMLIGHTMISC`).
    pub(crate) kind: std::sync::OnceLock<DimKind>,
    /// Sea level of its generator, read at first use (`mobs::surface::sea_level`).
    pub(crate) sea_level: std::sync::OnceLock<i32>,
    /// Region files kept open for reading between loads (`RUSTCRAFT_OPT_REGION_HANDLE_CACHE`),
    /// shared by the clones; closed with the last clone or by [`Dimension::close_region_files`].
    pub(crate) region_files: std::sync::Arc<SharedRegions>,
    /// Chunks that could not be read, or found in the wrong place, shared by the clones until the
    /// server tells the player.
    pub(crate) failed_reads: std::sync::Arc<FailedChunks>,
}

/// Flags of a dimension type, same rules as the lookups they replace: unknown type
/// = sky, no ceiling, no "nether" lighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DimKind {
    /// Sky light (first type of that name; absent: true).
    pub sky: bool,
    /// Ceiling (first type of that name; absent: false).
    pub ceiling: bool,
    /// Sky without a ceiling (first type of that name; absent: true): weather exists.
    pub weather: bool,
    /// Ambient light (first type of that name; absent: 0): how far the mobs' brightness curve
    /// is raised towards full light.
    pub ambient_light: f32,
    /// Lava flows and pushes fast (`gameplay/fast_lava` of the type's file; absent: false).
    pub fast_lava: bool,
    /// The type applies the game's day timeline (night, what sleeps, burns or wakes with it).
    pub day: bool,
    /// The type applies the game's moon timeline.
    pub moon: bool,
    /// `has_fixed_time` of the type's file (absent: false): neither bright nor dark outside.
    pub fixed_time: bool,
    /// Sky light level the type gives by itself, before the day and the weather (full: 15).
    pub sky_level: f32,
}

impl DimKind {
    pub(crate) fn of(data: &VersionData, name: &str) -> DimKind {
        let t = data.dimension_types.iter().find(|t| t.name == name);
        DimKind {
            sky: t.is_none_or(|t| t.has_skylight),
            ceiling: t.is_some_and(|t| t.has_ceiling),
            weather: t.is_none_or(|t| t.has_skylight && !t.has_ceiling),
            ambient_light: t.map_or(0.0, |t| t.ambient_light),
            // Read from the pack stack by `Server::dim_kind`.
            fast_lava: false,
            day: false,
            moon: false,
            fixed_time: false,
            sky_level: t.map_or(15.0, |t| {
                let own = t.attributes.iter().filter(|e| e.attr == "gameplay/sky_light_level");
                own.fold(15.0, |level, e| rc_env::apply(rc_env::Kind::Float, e.op, [level, 0.0, 0.0, 0.0], e.arg)[0])
            }),
        }
    }
}

/// Folder of a dimension: `dimensions/<namespace>/<name>`.
pub fn dimension_dir(world: &Path, name: &str) -> PathBuf {
    let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
    world.join("dimensions").join(ns).join(path)
}

impl Dimension {
    pub fn new(world: &Path, name: &str, height: Height) -> Dimension {
        Dimension {
            name: name.to_owned(),
            dir: dimension_dir(world, name),
            height,
            generator: None,
            kind: std::sync::OnceLock::new(),
            sea_level: std::sync::OnceLock::new(),
            region_files: Default::default(),
            failed_reads: Default::default(),
        }
    }

    /// The same dimension, its chunks made by a generator of type `generator`.
    pub(crate) fn with_generator(self, generator: Option<&str>) -> Dimension {
        Dimension { generator: generator.map(str::to_owned), ..self }
    }

    /// Region file of a chunk in the folder `sub` (`region`, `entities`, `poi`).
    pub(crate) fn region_path(&self, sub: &str, (x, z): (i32, i32)) -> PathBuf {
        self.dir.join(sub).join(region_name(x, z))
    }

    /// A chunk of the folder `sub` that could not be read, noted for the player.
    pub(crate) fn note_failed_read(&self, sub: &str, chunk: (i32, i32), error: String) {
        self.failed_reads.note_read(self.region_path(sub, chunk), chunk, error, false);
    }

    /// The raw compound a read of the folder `sub` gave.
    fn raw_chunk(&self, sub: &str, p: (i32, i32), read: Result<Option<ParsedRoot>, Unreadable>) -> RawRead {
        match read {
            Ok(None) => Ok(None),
            Ok(Some(Ok(mut root))) => {
                if sub == "region" {
                    chunk::settle_at(&mut root, p);
                }
                Ok(Some(root))
            }
            Ok(Some(Err(e))) => Err(Unreadable::Damaged(e.to_string())),
            Err(e) => {
                if e.counts_as_absent() {
                    eprintln!("chunk {p:?} of {}: {e}, taken as absent", self.dir.join(sub).display());
                }
                Err(e)
            }
        }
    }

    /// Renames the dimension in a test (its flags follow).
    #[cfg(test)]
    pub(crate) fn rename(&mut self, name: &str) {
        self.name = name.to_owned();
        self.sea_level = std::sync::OnceLock::new();
        self.kind = std::sync::OnceLock::new();
    }

    /// Closes the region files kept for reading (world closed: its folder may be deleted, renamed
    /// or recreated next, which an open file prevents on Windows).
    pub fn close_region_files(&self) {
        self.region_files.close_all();
    }

    pub fn region_dir(&self) -> PathBuf {
        self.dir.join("region")
    }

    /// Region files present: region coordinates.
    pub fn regions(&self) -> Vec<(i32, i32)> {
        let Ok(rd) = std::fs::read_dir(self.region_dir()) else { return Vec::new() };
        rd.flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let mut p = name.strip_prefix("r.")?.strip_suffix(".mca")?.split('.');
                Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?))
            })
            .collect()
    }

    /// One chunk read on the calling thread: an occasional read from the server thread (the biome
    /// of a neighbour not loaded) skips the grouping by region and the two pool hand-overs of
    /// [`Dimension::load`], which cost more than the read of an absent chunk itself.
    pub(crate) fn load_one(&self, (x, z): (i32, i32), data: &VersionData, states: &States) -> Load {
        let plan = LoadPlan::from_switches();
        if !(plan.shared_handle && plan.handle_cache) {
            return self.load(&[(x, z)], data, states).pop().map_or(Load::Absent, |(_, load)| load);
        }
        let file = self.region_files.get(&self.region_dir().join(region_name(x, z)));
        read_one_shared(file.as_ref().map(Option::as_deref), x, z, plan.read, data, states, self)
    }

    /// Biome of one cell of a chunk as saved complete, read on the calling thread without
    /// converting the chunk (see [`crate::chunk::saved_biome_cell`]); `None` when absent, not
    /// complete or unreadable. Without the kept region files, the chunk is read whole.
    pub(crate) fn saved_biome_cell(
        &self,
        (x, z): (i32, i32),
        section_y: i32,
        cell: usize,
        data: &VersionData,
        states: &States,
    ) -> Option<u32> {
        let plan = LoadPlan::from_switches();
        if !(plan.shared_handle && plan.handle_cache) {
            let Load::Loaded(chunk) = self.load_one((x, z), data, states) else { return None };
            let section = usize::try_from(section_y - self.height.min_section()).ok()?;
            return Some(chunk.sections.get(section)?.biomes.get(cell));
        }
        let file = self.region_files.get(&self.region_dir().join(region_name(x, z))).ok()??;
        let root = file.read_then(local_index(x, z), x, z, plan.read, crate::nbtio::parse_root).ok()??.ok()?;
        crate::chunk::saved_biome_cell(root, section_y, cell, states, self.height, &self.name, self.generator.as_deref())
    }

    /// Loads chunks: grouped by region, one task per region.
    pub fn load(&self, chunks: &[(i32, i32)], data: &VersionData, states: &States) -> Vec<((i32, i32), Load)> {
        self.load_split_with(chunks, data, states, usize::MAX, LoadPlan::from_switches())
    }

    /// Like [`Dimension::load`], each region split into tasks of at most `per_task` chunks: a
    /// small list taken from one or two regions then occupies several threads instead of one or
    /// two. Same outcomes, in the same order per region.
    pub(crate) fn load_split_with(
        &self,
        chunks: &[(i32, i32)],
        data: &VersionData,
        states: &States,
        per_task: usize,
        plan: LoadPlan,
    ) -> Vec<((i32, i32), Load)> {
        let dir = self.region_dir();
        let tasks = tasks_by_region(chunks, per_task);
        if !plan.shared_handle {
            // Old path: every task opens its region file again.
            return tasks
                .into_par_iter()
                .flat_map_iter(|((rx, rz), list)| {
                    let path = dir.join(region_name(rx << 5, rz << 5));
                    let mut file = open_for_reading(&path, plan.read);
                    list.into_iter()
                        .map(|(x, z)| {
                            let load = match file.as_mut() {
                                Ok(Some(f)) => read_one(f, x, z, data, states, self),
                                Ok(None) => Load::Absent,
                                Err(e) => Load::Unreadable(e.clone()),
                            };
                            ((x, z), load)
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        let files = self.open_regions(&dir, &tasks, plan);
        self.read_tasks(tasks, plan, none_open(&files), |r, (x, z)| {
            read_one_shared(file_of(&files, r), x, z, plan.read, data, states, self)
        })
    }

    /// The three region folders of `chunks` in one pass (`off_pool`): one list of jobs instead of
    /// three waits, each as long as its fullest region.
    pub(crate) fn load_saved(
        &self,
        chunks: &[(i32, i32)],
        data: &VersionData,
        states: &States,
        per_task: usize,
        plan: LoadPlan,
    ) -> Vec<((i32, i32), Saved)> {
        let tasks = tasks_by_region(chunks, per_task);
        let [blocks, entities, poi] =
            ["region", "entities", "poi"].map(|sub| self.open_regions(&self.dir.join(sub), &tasks, plan));
        let nothing_saved = none_open(&blocks) && none_open(&entities) && none_open(&poi);
        let raw = |sub, f, p| self.raw_chunk(sub, p, read_raw_shared(f, p, plan.read));
        self.read_tasks(tasks, plan, nothing_saved, |r, (x, z)| Saved {
            entities: raw("entities", file_of(&entities, r), (x, z)),
            poi: raw("poi", file_of(&poi, r), (x, z)),
            chunk: read_one_shared(file_of(&blocks, r), x, z, plan.read, data, states, self),
        })
    }

    /// Runs `read` (region, chunk) over `tasks`, results in task order. On the shared pool, a task
    /// per piece of work; with `off_pool`, a short list, or one the pool would give no more threads
    /// than ours, stays with the calling thread and its helpers, and a list without any region file
    /// (`nothing_saved`) with the calling thread alone.
    fn read_tasks<T: Send>(
        &self,
        tasks: Vec<RegionTask>,
        plan: LoadPlan,
        nothing_saved: bool,
        read: impl Fn((i32, i32), (i32, i32)) -> T + Sync,
    ) -> Vec<((i32, i32), T)> {
        let read_list = |r: (i32, i32), list: &[(i32, i32)]| {
            #[cfg(test)]
            self.region_files.note_thread();
            list.iter().map(|&p| (p, read(r, p))).collect::<Vec<_>>()
        };
        let threads = if nothing_saved { 1 } else { own_threads() };
        let short = || tasks.len() <= threads || tasks.iter().map(|t| t.1.len()).sum::<usize>() <= SHORT_LIST;
        if plan.off_pool && (nothing_saved || short()) {
            let read_list = &read_list;
            let jobs: Vec<_> = tasks
                .iter()
                .flat_map(|(r, list)| list.chunks(CHUNKS_PER_JOB).map(move |part| move || read_list(*r, part)))
                .collect();
            let cores = crate::helper_pool::logical_cores();
            let read = crate::helper_pool::run_in_order_at_most(cores, threads, jobs);
            return read.into_iter().flatten().collect();
        }
        tasks.into_par_iter().flat_map_iter(|(r, list)| read_list(r, &list)).collect()
    }

    /// Raw compounds of a region folder, one task per region; `None`: absent or unreadable. For
    /// those who write over what they do not find: [`Dimension::read_raw`].
    pub fn load_raw(&self, sub: &str, chunks: &[(i32, i32)]) -> Vec<((i32, i32), Option<rc_proto::nbt::Nbt>)> {
        self.read_raw(sub, chunks).into_iter().map(|(p, raw)| (p, raw.ok().flatten())).collect()
    }

    /// The structure starts chunk `chunk` records on disk ([`chunk::stored_starts`]). `None`: no such
    /// chunk, or not readable.
    pub(crate) fn stored_starts(&self, chunk: (i32, i32)) -> Option<rc_proto::nbt::Nbt> {
        let root = self.load_raw("region", &[chunk]).pop()?.1?;
        chunk::stored_starts(root, &self.name, self.generator.as_deref())
    }

    /// Like [`Dimension::load_raw`], with why a chunk could not be read. Lists are only read here by
    /// the generation thread: work of the background, left on the shared pool.
    pub(crate) fn read_raw(&self, sub: &str, chunks: &[(i32, i32)]) -> Vec<((i32, i32), RawRead)> {
        let plan = LoadPlan { off_pool: false, ..LoadPlan::from_switches() };
        self.load_raw_split_with(sub, chunks, usize::MAX, plan)
    }

    /// The raw compounds of the chunks of `chunks` that an older version may have made or that hold
    /// structure starts; the bytes of the others are searched but not parsed.
    pub(crate) fn read_maybe_old(&self, chunks: &[(i32, i32)]) -> Vec<((i32, i32), Result<Seen, Unreadable>)> {
        let plan = LoadPlan { off_pool: false, ..LoadPlan::from_switches() };
        let tasks = tasks_by_region(chunks, MAYBE_OLD_PER_TASK);
        let files = self.open_regions(&self.region_dir(), &tasks, plan);
        self.read_tasks(tasks, plan, none_open(&files), |r, (x, z)| {
            let Some(f) = file_of(&files, r).map_err(Unreadable::clone)? else { return Ok(Seen::Nothing) };
            let mut seen = Seen::Nothing;
            let read = f.read_then(local_index(x, z), x, z, plan.read, |bytes| match chunk::glance(bytes) {
                Glance::Read => Some(crate::nbtio::parse_root(bytes)),
                Glance::WithoutStarts => {
                    seen = Seen::WithoutStarts;
                    None
                }
                Glance::NotBegun => None,
            });
            Ok(self.raw_chunk("region", (x, z), read.map(Option::flatten))?.map_or(seen, Seen::Chunk))
        })
    }

    /// Like [`Dimension::read_raw`], regions split as in [`Dimension::load_split_with`].
    pub(crate) fn load_raw_split_with(
        &self,
        sub: &str,
        chunks: &[(i32, i32)],
        per_task: usize,
        plan: LoadPlan,
    ) -> Vec<((i32, i32), RawRead)> {
        let dir = self.dir.join(sub);
        let tasks = tasks_by_region(chunks, per_task);
        if !plan.shared_handle {
            // Old path: every task opens its region file again.
            return tasks
                .into_par_iter()
                .flat_map_iter(|((rx, rz), list)| {
                    let mut file = open_for_reading(&dir.join(format!("r.{rx}.{rz}.mca")), plan.read);
                    list.into_iter()
                        .map(|(x, z)| {
                            let read = match file.as_mut() {
                                Ok(Some(f)) => f.read(local_index(x, z), x, z),
                                Ok(None) => return ((x, z), Ok(None)),
                                Err(e) => Err(e.clone()),
                            };
                            let read = read.map(|b| b.map(|b| crate::nbtio::parse_root(&b)));
                            ((x, z), self.raw_chunk(sub, (x, z), read))
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        let files = self.open_regions(&dir, &tasks, plan);
        self.read_tasks(tasks, plan, none_open(&files), |r, p| {
            self.raw_chunk(sub, p, read_raw_shared(file_of(&files, r), p, plan.read))
        })
    }

    /// Each region file of `tasks` opened once for this load, side by side on the pool, or one after
    /// the other on the calling thread (`off_pool`: a missing file, the usual case where the world
    /// is being generated, costs microseconds); taken from (and left in) the dimension's kept files
    /// with `handle_cache`.
    fn open_regions(&self, folder: &Path, tasks: &[RegionTask], plan: LoadPlan) -> OpenRegions {
        let mut regions: Vec<(i32, i32)> = tasks.iter().map(|t| t.0).collect();
        regions.sort_unstable();
        regions.dedup();
        let open = |(rx, rz): (i32, i32)| {
            #[cfg(test)]
            self.region_files.note_thread();
            let path = folder.join(format!("r.{rx}.{rz}.mca"));
            let file = if plan.handle_cache {
                self.region_files.get(&path)
            } else {
                if_there(&path, SharedRegion::open(&path)).map(|f| f.map(std::sync::Arc::new))
            };
            ((rx, rz), file)
        };
        if plan.off_pool {
            return regions.into_iter().map(open).collect();
        }
        regions.into_par_iter().map(open).collect()
    }

    /// The chunks `chunks` read whatever their status, as if their generation was finished: for
    /// their blocks only.
    pub(crate) fn load_as_finished(
        &self,
        chunks: &[(i32, i32)],
        data: &VersionData,
        states: &States,
    ) -> Vec<((i32, i32), Load)> {
        let read = |root: Option<rc_proto::nbt::Nbt>| {
            let Some(mut root) = root else { return Load::Absent };
            if let Err(why) = chunk::upgrade(&mut root, &self.name, self.generator.as_deref()) {
                return Load::Skipped(why);
            }
            crate::nbtio::set(&mut root, "Status", rc_proto::nbt::Nbt::String("minecraft:full".into()));
            chunk::parse(root, data, states, self.height).map_or_else(Load::Skipped, |c| Load::Loaded(Box::new(c)))
        };
        self.read_raw("region", chunks)
            .into_iter()
            .map(|(p, root)| (p, root.map_or_else(Load::Unreadable, read)))
            .collect()
    }

    /// All chunks present in the dimension (tests, measurements).
    pub fn load_everything(&self, data: &VersionData, states: &States) -> Vec<((i32, i32), Load)> {
        self.load_everything_with(data, states, LoadPlan::from_switches())
    }

    pub(crate) fn load_everything_with(
        &self,
        data: &VersionData,
        states: &States,
        plan: LoadPlan,
    ) -> Vec<((i32, i32), Load)> {
        let dir = self.region_dir();
        if !plan.shared_handle {
            // Old path: one task per region file.
            return self
                .regions()
                .into_par_iter()
                .flat_map_iter(|(rx, rz)| {
                    let path = dir.join(format!("r.{rx}.{rz}.mca"));
                    let Ok(Some(mut f)) = open_for_reading(&path, plan.read) else { return Vec::new() };
                    let present: Vec<usize> = f.present().collect();
                    present
                        .into_iter()
                        .map(|i| {
                            let (x, z) = ((rx << 5) + (i & 31) as i32, (rz << 5) + (i >> 5) as i32);
                            ((x, z), read_one(&mut f, x, z, data, states, self))
                        })
                        .collect()
                })
                .collect();
        }
        // Every file opened once (side by side, freshly: the header lists what is present now),
        // then every chunk is its own piece of work: a full region no longer keeps one thread
        // busy while the others wait.
        let opened: Vec<((i32, i32), SharedRegion)> = self
            .regions()
            .into_par_iter()
            .filter_map(|(rx, rz)| Some(((rx, rz), SharedRegion::open(&dir.join(format!("r.{rx}.{rz}.mca"))).ok()?)))
            .collect();
        let work: Vec<(&SharedRegion, (i32, i32))> = opened
            .iter()
            .flat_map(|((rx, rz), f)| {
                f.present().map(move |i| (f, ((rx << 5) + (i & 31) as i32, (rz << 5) + (i >> 5) as i32)))
            })
            .collect();
        work.into_par_iter()
            .map(|(f, (x, z))| ((x, z), read_one_shared(Ok(Some(f)), x, z, plan.read, data, states, self)))
            .collect()
    }
}

/// Chunks per pool task of [`Dimension::read_maybe_old`]: inflating one costs about 0.1 ms.
const MAYBE_OLD_PER_TASK: usize = 8;

/// The open file of region `r`, if there is one, or why it does not open.
fn file_of(files: &OpenRegions, r: (i32, i32)) -> Result<Option<&SharedRegion>, &Unreadable> {
    files.get(&r).map_or(Ok(None), |f| f.as_ref().map(Option::as_deref))
}

fn none_open(files: &OpenRegions) -> bool {
    files.values().all(|f| !matches!(f, Ok(Some(_))))
}

/// Chunks of one region read by one pool task.
type RegionTask = ((i32, i32), Vec<(i32, i32)>);

/// Chunks grouped by region, each region cut into tasks of at most `per_task` chunks (in list
/// order). Listed first: a small hash table (a few regions) is not split between the threads
/// (a single group of slots), loading went region after region.
fn tasks_by_region(chunks: &[(i32, i32)], per_task: usize) -> Vec<RegionTask> {
    let mut by_region: HashMap<(i32, i32), Vec<(i32, i32)>> = HashMap::new();
    for &(x, z) in chunks {
        by_region.entry((x >> 5, z >> 5)).or_default().push((x, z));
    }
    let per_task = per_task.max(1);
    by_region
        .into_iter()
        .flat_map(|(r, list)| {
            if list.len() <= per_task {
                vec![(r, list)]
            } else {
                list.chunks(per_task).map(|c| (r, c.to_vec())).collect()
            }
        })
        .collect()
}

/// A region file of its own for one task (old path), read the way `plan` says.
fn open_for_reading(path: &Path, plan: ReadPlan) -> Opened<RegionFile> {
    let mut f = if_there(path, RegionFile::open(path, false))?;
    if let Some(f) = &mut f {
        f.read_plan = plan;
    }
    Ok(f)
}

fn read_one(f: &mut RegionFile, x: i32, z: i32, data: &VersionData, states: &States, dim: &Dimension) -> Load {
    match f.read(local_index(x, z), x, z) {
        Ok(Some(b)) => chunk_of(crate::nbtio::parse_root(&b), x, z, data, states, dim),
        Ok(None) => Load::Absent,
        Err(e) => Load::Unreadable(e),
    }
}

/// Like `read_one` on a shared file ([`file_of`]): the NBT is parsed straight from the inflated bytes.
fn read_one_shared(
    f: Result<Option<&SharedRegion>, &Unreadable>,
    x: i32,
    z: i32,
    plan: ReadPlan,
    data: &VersionData,
    states: &States,
    dim: &Dimension,
) -> Load {
    match read_raw_shared(f, (x, z), plan) {
        Ok(Some(root)) => chunk_of(root, x, z, data, states, dim),
        Ok(None) => Load::Absent,
        Err(e) => Load::Unreadable(e),
    }
}

/// Root compound of a chunk, or why its bytes are not one.
type ParsedRoot = Result<Nbt, crate::Error>;

/// Raw compound of a chunk in a shared file ([`file_of`], see [`Dimension::raw_chunk`]).
fn read_raw_shared(
    f: Result<Option<&SharedRegion>, &Unreadable>,
    (x, z): (i32, i32),
    plan: ReadPlan,
) -> Result<Option<ParsedRoot>, Unreadable> {
    let Some(f) = f.map_err(Unreadable::clone)? else { return Ok(None) };
    f.read_then(local_index(x, z), x, z, plan, crate::nbtio::parse_root)
}

fn chunk_of(
    root: Result<rc_proto::nbt::Nbt, crate::Error>,
    x: i32,
    z: i32,
    data: &VersionData,
    states: &States,
    dim: &Dimension,
) -> Load {
    let mut root = match root {
        Ok(r) => r,
        Err(e) => return Load::Skipped(Skip::Corrupt(e.to_string())),
    };
    let converted = match chunk::upgrade(&mut root, &dim.name, dim.generator.as_deref()) {
        Ok(converted) => converted,
        Err(s) => return Load::Skipped(s),
    };
    if let Some(stored) = chunk::settle_at(&mut root, (x, z)) {
        dim.failed_reads.note_misplaced(dim.region_path("region", (x, z)), (x, z), Some(stored));
    }
    match chunk::parse(root, data, states, dim.height) {
        // A converted chunk is written back at the next save: converted once.
        Ok(mut c) => {
            c.dirty |= converted;
            Load::Loaded(Box::new(c))
        }
        Err(s) => Load::Skipped(s),
    }
}

#[cfg(test)]
#[path = "world_tests.rs"]
mod tests;
