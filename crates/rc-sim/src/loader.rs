//! Saved chunks: reading outside the server thread and sending in slices.
//!
//! Two switches, read once (default 0 until the calm-machine scene bench has confirmed the
//! gain, teleportation included; `=1` enables):
//! - `RUSTCRAFT_OPT_CHUNKSTREAM`: the send queue is loaded and sent in slices under a time
//!   budget per tick, instead of being loaded entirely before the first send. The first
//!   slice always covers the spawn square (17 × 17 around the player); the rest waits for the next
//!   tick, without ever being marked sent.
//! - `RUSTCRAFT_OPT_ASYNC_LOAD`: the send queue is read by a separate thread (chunks, entities,
//!   points of interest), on the model of the generation thread. Finished batches are picked up
//!   at the start of the tick and adopted one by one, in request order, by the same code as the
//!   synchronous read. A position loaded in the meantime by another caller (synchronous read: it
//!   stays for the whole rest of the server) or out of view is dropped from the batch.
//!
//! Settings of these two paths (no effect on the old path, default 1):
//! `RUSTCRAFT_OPT_CHUNKSPLIT` (reads split into tasks of 4 chunks per region) and
//! `RUSTCRAFT_OPT_ASYNC_LATE` (second pickup just before the send of the tick),
//! `RUSTCRAFT_OPT_ASYNC_NEARSYNC` (both paths together: spawn square read immediately);
//! tick budget:
//! `RUSTCRAFT_CHUNKSTREAM_MS`.
//!
//! The official game also loads its chunks asynchronously: a chunk that arrives one or
//! several ticks later is neither perceptible nor detectable by a server; the set of
//! chunks sent, their content and the saved state do not change (`tests_opt`, module
//! `loading`).

use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use hashbrown::HashSet;
use rc_data::VersionData;
use rc_datafix::Outcome;
use rc_proto::nbt::Nbt;

use crate::states::States;
use crate::region::Unreadable;
use crate::world::{Dimension, Load, LoadPlan, RawRead};

/// Half-side of the square always processed in the first slice of a send (17 × 17).
pub(crate) const SPAWN_RADIUS: i32 = 8;
/// Following slices: number of chunks loaded (or requested) then sent at once.
pub(crate) const SLICE: usize = 32;

/// Budget of a sliced send (ms per tick, `RUSTCRAFT_CHUNKSTREAM_MS`, default 10).
pub(crate) fn budget() -> std::time::Duration {
    static C: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let ms =
        *C.get_or_init(|| rc_data::env_str!("RUSTCRAFT_CHUNKSTREAM_MS").and_then(|v| v.parse().ok()).unwrap_or(10));
    std::time::Duration::from_millis(ms)
}

#[cfg(test)]
thread_local! {
    /// Tests: (sliced send, separate read) forced on this thread.
    pub(crate) static TEST_OPT: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) };
    /// Tests: deliberate sabotage (0 none); see `tests_opt::loading`.
    pub(crate) static SABOTAGE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// Tests: positions adopted, in order (synchronous path as well as picked-up batches).
    pub(crate) static ADOPTED: std::cell::RefCell<Vec<(i32, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn sabotage() -> u8 {
    SABOTAGE.with(std::cell::Cell::get)
}

/// Sliced send under budget (`RUSTCRAFT_OPT_CHUNKSTREAM`).
pub(crate) fn stream_on() -> bool {
    #[cfg(test)]
    if let Some((s, _)) = TEST_OPT.with(std::cell::Cell::get) {
        return s;
    }
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::generation::opt_switch(&C, "RUSTCRAFT_OPT_CHUNKSTREAM", false)
}

/// Reading of the send queue on a separate thread (`RUSTCRAFT_OPT_ASYNC_LOAD`).
pub(crate) fn async_on() -> bool {
    #[cfg(test)]
    if let Some((_, a)) = TEST_OPT.with(std::cell::Cell::get) {
        return a;
    }
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::generation::opt_switch(&C, "RUSTCRAFT_OPT_ASYNC_LOAD", false)
}

/// Sliced send AND separate read: the first slice (spawn square) is read immediately
/// on the server thread, the rest on the read thread (`RUSTCRAFT_OPT_ASYNC_NEARSYNC`,
/// default 1). Without it, the first chunks wait for the end of the read and the next tick.
pub(crate) fn near_sync() -> bool {
    #[cfg(test)]
    if let Some(v) = TEST_NEAR.with(std::cell::Cell::get) {
        return v;
    }
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::generation::opt_switch(&C, "RUSTCRAFT_OPT_ASYNC_NEARSYNC", true)
}

#[cfg(test)]
thread_local! {
    /// Tests: spawn square read immediately, forced on this thread.
    pub(crate) static TEST_NEAR: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Second pickup of the read thread, just before the chunks of the tick are sent
/// (`RUSTCRAFT_OPT_ASYNC_LATE`, default 1; only acts with the separate read). Without it, a batch finished
/// during the tick waits for the start of the next (up to 50 ms more before its send).
pub(crate) fn late_poll() -> bool {
    #[cfg(test)]
    if let Some(v) = TEST_LATE.with(std::cell::Cell::get) {
        return v;
    }
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::generation::opt_switch(&C, "RUSTCRAFT_OPT_ASYNC_LATE", true)
}

#[cfg(test)]
thread_local! {
    /// Tests: second pickup forced on this thread.
    pub(crate) static TEST_LATE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Reads of the two new paths split into tasks of at most 4 chunks
/// (`RUSTCRAFT_OPT_CHUNKSPLIT`, default 1; `0`: one task per region like the old path).
/// A slice of 32 neighbouring chunks fits in one or two regions: without splitting, it is
/// read on one or two threads.
pub(crate) fn per_task() -> usize {
    #[cfg(test)]
    if let Some(v) = TEST_SPLIT.with(std::cell::Cell::get) {
        return if v { PER_TASK } else { usize::MAX };
    }
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if crate::generation::opt_switch(&C, "RUSTCRAFT_OPT_CHUNKSPLIT", true) { PER_TASK } else { usize::MAX }
}

const PER_TASK: usize = 4;

#[cfg(test)]
thread_local! {
    /// Tests: splitting of reads forced on this thread.
    pub(crate) static TEST_SPLIT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Everything read from disk for a list of chunks, before adopting it. Entity and point of
/// interest chunks are converted to the current data version when older.
pub(crate) struct Read {
    pub(crate) chunks: Vec<((i32, i32), Load)>,
    pub(crate) entities: Vec<((i32, i32), Option<Nbt>)>,
    pub(crate) poi: Vec<((i32, i32), Option<Nbt>)>,
    /// Entity chunks older than the conversion covers, or whose conversion failed: not read (left
    /// out of `entities`), and never to be written over.
    pub(crate) too_old_entities: Vec<(i32, i32)>,
    /// The same of `poi`.
    pub(crate) too_old_poi: Vec<(i32, i32)>,
    /// Chunks a folder holds and could not give (empty in `entities` and `poi`), told to the host
    /// once adopted.
    pub(crate) unread: Vec<Unread>,
}

/// A chunk of the folder `folder` that could not be read.
pub(crate) struct Unread {
    pub(crate) folder: &'static str,
    pub(crate) chunk: (i32, i32),
    pub(crate) why: Unreadable,
}

impl Read {
    /// Reading of the three region folders (no server state touched), tasks of at most
    /// `per_task` chunks per region.
    pub(crate) fn of(
        dim: &Dimension,
        list: &[(i32, i32)],
        data: &VersionData,
        states: &States,
        per_task: usize,
    ) -> Read {
        Read::with(dim, list, data, states, per_task, LoadPlan::from_switches())
    }

    pub(crate) fn with(
        dim: &Dimension,
        list: &[(i32, i32)],
        data: &VersionData,
        states: &States,
        per_task: usize,
        plan: LoadPlan,
    ) -> Read {
        let (chunks, entities, poi) = if plan.shared_handle && plan.off_pool {
            let mut parts = (Vec::new(), Vec::new(), Vec::new());
            for (p, saved) in dim.load_saved(list, data, states, per_task, plan) {
                parts.0.push((p, saved.chunk));
                parts.1.push((p, saved.entities));
                parts.2.push((p, saved.poi));
            }
            parts
        } else {
            let raw = |sub| dim.load_raw_split_with(sub, list, per_task, plan);
            let (entities, poi) = (raw("entities"), raw("poi"));
            (dim.load_split_with(list, data, states, per_task, plan), entities, poi)
        };
        Read::assembled(dim, chunks, entities, poi)
    }

    /// What the three folders gave, sorted out and converted.
    pub(crate) fn assembled(
        dim: &Dimension,
        chunks: Vec<((i32, i32), Load)>,
        entities: Vec<((i32, i32), RawRead)>,
        poi: Vec<((i32, i32), RawRead)>,
    ) -> Read {
        let mut unread = Vec::new();
        for (p, load) in &chunks {
            let why = match load {
                Load::Unreadable(e) => e.clone(),
                Load::Skipped(crate::chunk::Skip::Corrupt(e)) => Unreadable::Damaged(e.clone()),
                _ => continue,
            };
            unread.push(Unread { folder: "region", chunk: *p, why });
        }
        let entities = given("entities", entities, &mut unread);
        let poi = given("poi", poi, &mut unread);
        let (entities, too_old_entities) = upgraded(entities, rc_datafix::FileKind::EntityChunk);
        // Entities stored in the place of another chunk's: used there, like the game, which says so.
        for (p, nbt) in &entities {
            let Some(nbt) = nbt else { continue };
            let stored = match nbt.get("Position") {
                Some(Nbt::IntArray(at)) if at.len() == 2 => Some((at[0], at[1])),
                _ => None,
            };
            if stored != Some(*p) {
                dim.failed_reads.note_misplaced(dim.region_path("entities", *p), *p, stored);
            }
        }
        // Points of interest too old to convert are read as absent: the loaded chunk's blocks
        // give them again, for this session (only the claims are missing).
        let (poi, too_old_poi) = upgraded(poi, rc_datafix::FileKind::PoiChunk);
        Read { chunks, entities, poi, too_old_entities, too_old_poi, unread }
    }

    /// Keeps only the positions of `keep`.
    pub(crate) fn retain(&mut self, keep: &HashSet<(i32, i32)>) {
        self.chunks.retain(|(p, _)| keep.contains(p));
        self.entities.retain(|(p, _)| keep.contains(p));
        self.poi.retain(|(p, _)| keep.contains(p));
        self.too_old_entities.retain(|p| keep.contains(p));
        self.too_old_poi.retain(|p| keep.contains(p));
        self.unread.retain(|u| keep.contains(&u.chunk));
    }
}

/// Raw compounds of a region folder, by position (absent: `None`).
pub(crate) type RawChunks = Vec<((i32, i32), Option<Nbt>)>;

/// The chunks `folder` gave; those it could not give become absent, listed in `unread`.
fn given(folder: &'static str, list: Vec<((i32, i32), RawRead)>, unread: &mut Vec<Unread>) -> RawChunks {
    let take = |(chunk, raw): ((i32, i32), RawRead)| {
        let nbt = raw.unwrap_or_else(|why| {
            unread.push(Unread { folder, chunk, why });
            None
        });
        (chunk, nbt)
    };
    list.into_iter().map(take).collect()
}

/// Raw chunks of `kind` brought to the current data version (as the game does when it reads
/// them); those older than the conversion covers become absent, listed apart, like those whose
/// conversion fails (only told to the log, as in the game).
pub(crate) fn upgraded(list: RawChunks, kind: rc_datafix::FileKind) -> (RawChunks, Vec<(i32, i32)>) {
    let mut too_old = Vec::new();
    let list = list
        .into_iter()
        .map(|(p, nbt)| {
            let nbt = nbt.and_then(|mut root| {
                let why = match crate::nbtio::upgrade(kind, &mut root, &rc_datafix::Context::default()) {
                    Outcome::Current | Outcome::Newer(_) | Outcome::Upgraded(_) => return Some(root),
                    Outcome::TooOld(version) => format!("data of version {version}, too old to be converted"),
                    Outcome::Failed(failure) => failure.to_string(),
                };
                eprintln!("singleplayer: {kind:?} {p:?} ignored: {why}");
                too_old.push(p);
                None
            });
            (p, nbt)
        })
        .collect();
    (list, too_old)
}

/// Batch read by the thread: dimension, positions in request order, contents.
pub(crate) struct Batch {
    pub(crate) dim: String,
    pub(crate) list: Vec<(i32, i32)>,
    pub(crate) read: Read,
}

struct Job {
    dim: Dimension,
    list: Vec<(i32, i32)>,
    per_task: usize,
}

/// Server side of the read thread.
pub(crate) struct Loader {
    tx: Option<Sender<Job>>,
    rx: Receiver<Batch>,
    /// Positions requested not yet adopted (dimension `dim`).
    pub(crate) pending: HashSet<(i32, i32)>,
    pub(crate) dim: String,
    thread: Option<JoinHandle<()>>,
}

impl Loader {
    pub(crate) fn start(data: Arc<VersionData>, states: Arc<States>) -> Option<Loader> {
        let (tx, rx_in) = crossbeam_channel::unbounded::<Job>();
        let (tx_out, rx) = crossbeam_channel::unbounded::<Batch>();
        let thread = std::thread::Builder::new()
            .name("solo-read".into())
            .spawn(move || serve(&rx_in, &tx_out, |j| Read::of(&j.dim, &j.list, &data, &states, j.per_task)))
            .ok()?;
        Some(Loader { tx: Some(tx), rx, pending: HashSet::new(), dim: String::new(), thread: Some(thread) })
    }

    /// Requests the reading of `list` (priority order); positions already waiting are
    /// skipped. A request for another dimension forgets the wait of the previous one (its batches
    /// will be dropped on arrival).
    pub(crate) fn want(&mut self, dim: &Dimension, list: &[(i32, i32)]) {
        if self.dim != dim.name {
            self.pending.clear();
            self.dim.clone_from(&dim.name);
        }
        let list: Vec<(i32, i32)> = list.iter().copied().filter(|p| self.pending.insert(*p)).collect();
        if list.is_empty() {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job { dim: dim.clone(), list, per_task: per_task() });
        }
    }

    /// Finished batches, in request order (without waiting).
    pub(crate) fn ready(&self) -> Vec<Batch> {
        self.rx.try_iter().collect()
    }

    /// Tests: finished batches not yet picked up.
    #[cfg(test)]
    pub(crate) fn ready_len(&self) -> usize {
        self.rx.len()
    }
}

/// Body of the read thread: reads the jobs in order and sends each batch back, until the server
/// side hangs up (no more jobs, or no one left to receive the batches).
fn serve(jobs: &Receiver<Job>, out: &Sender<Batch>, read: impl Fn(&Job) -> Read) {
    while let Ok(j) = jobs.recv() {
        let read = read(&j);
        if out.send(Batch { dim: j.dim.name, list: j.list, read }).is_err() {
            return;
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Hang up on both sides: the jobs still queued would otherwise all be read (and their
        // batches kept) while the world closes, the sender of the batches only failing once the
        // receiver is gone. The read already started is waited for.
        self.tx = None;
        self.rx = crossbeam_channel::never();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closing the loader waits for the read in progress and reads no job queued behind it.
    /// The read in progress keeps sending (empty) batches until the receiver is gone, so that it
    /// only ends once the loader has hung up on the batches too; the 120 s bound is an
    /// anti-hang guard (a loader that never hangs up fails the test after it).
    #[test]
    fn closing_skips_the_queued_reads() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = Arc::new(AtomicUsize::new(0));
        let (tx, jobs) = crossbeam_channel::unbounded::<Job>();
        let (out, rx) = crossbeam_channel::unbounded::<Batch>();
        let (started_tx, started) = crossbeam_channel::bounded::<()>(1);
        let empty = || Read { chunks: Vec::new(), entities: Vec::new(), poi: Vec::new(), too_old_entities: Vec::new(), too_old_poi: Vec::new(), unread: Vec::new() };
        let counted = reads.clone();
        let gave_up = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gave_up_here = gave_up.clone();
        let spy = out.clone();
        let thread = std::thread::spawn(move || {
            serve(&jobs, &out, |j| {
                if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _ = started_tx.send(());
                    let guard = std::time::Instant::now();
                    // Stays in the read until the receiver of the batches is gone.
                    while spy.send(Batch { dim: String::new(), list: j.list.clone(), read: empty() }).is_ok() {
                        if guard.elapsed().as_secs() >= 120 {
                            gave_up_here.store(true, Ordering::SeqCst);
                            break;
                        }
                        std::thread::yield_now();
                    }
                }
                empty()
            });
        });
        let dim = Dimension::new(
            std::path::Path::new("unused"),
            crate::dims::OVERWORLD,
            crate::chunk::Height { min_y: -64, sections: 24 },
        );
        for i in 0..3 {
            tx.send(Job { dim: dim.clone(), list: vec![(i, 0)], per_task: 4 }).unwrap();
        }
        let loader = Loader {
            tx: Some(tx),
            rx,
            pending: HashSet::new(),
            dim: String::new(),
            thread: Some(thread),
        };
        started.recv_timeout(std::time::Duration::from_secs(120)).expect("first read started");
        drop(loader);
        assert!(!gave_up.load(Ordering::SeqCst), "the loader never hung up on the batches");
        assert_eq!(reads.load(Ordering::SeqCst), 1, "only the read in progress ran");
    }
}
