//! What the storage of the open world has to tell its player, like the game's integrated server:
//! the chunks it could not read or write, and a disk nearly full. The client takes the alerts from
//! here, beside the connection: they outlive it (the closing save may fail too), and no guest of
//! the world is concerned.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use hashbrown::HashSet;

use crate::server::Server;

/// A chunk of the world that could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkFailure {
    /// While reading it, otherwise while writing it.
    pub load: bool,
    /// Name of the world's folder.
    pub level: String,
    pub dimension: String,
    /// What was read or written: `chunk`, `entities` or `poi`.
    pub storage: &'static str,
    pub chunk: (i32, i32),
    pub error: String,
}

/// Alerts of one open world, shared by its server and the client.
#[derive(Debug, Default)]
pub struct StorageAlerts {
    failures: Mutex<Vec<ChunkFailure>>,
    low_disk: AtomicBool,
}

impl StorageAlerts {
    /// The failures since the last call, in order.
    pub fn take_failures(&self) -> Vec<ChunkFailure> {
        std::mem::take(&mut *self.failures.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Whether the disk was found nearly full since the last call.
    pub fn take_low_disk(&self) -> bool {
        self.low_disk.swap(false, Ordering::AcqRel)
    }
}

/// A failure as noted by the thread that read or wrote the chunk.
#[derive(Debug, Clone)]
pub(crate) struct FailedChunk {
    /// The region file of the chunk.
    pub region: PathBuf,
    pub chunk: (i32, i32),
    pub load: bool,
    /// The chunk is used all the same: it was only stored in the place of another one.
    pub used: bool,
    pub error: String,
}

/// Failures noted by the reads of a dimension or by the write thread, until the server picks them up.
#[derive(Debug, Default)]
pub(crate) struct FailedChunks {
    noted: Mutex<Vec<FailedChunk>>,
    /// Region file and position of the chunks known to be in the wrong place: the server may look
    /// at the same one again and again (the biome of a neighbour), it is told once.
    misplaced: Mutex<HashSet<(PathBuf, (i32, i32))>>,
    /// Block chunks the disk failed to give, or in a compression this program does not know: what
    /// they hold may be sound, the generation never makes a chunk over them.
    maybe_sound: Mutex<HashSet<(i32, i32)>>,
}

impl FailedChunks {
    pub(crate) fn note(&self, failed: FailedChunk) {
        self.noted.lock().unwrap_or_else(PoisonError::into_inner).push(failed);
    }

    /// A chunk that says it is chunk `stored`: used where it was found.
    pub(crate) fn note_misplaced(&self, region: PathBuf, chunk: (i32, i32), stored: Option<(i32, i32)>) {
        let seen = &mut *self.misplaced.lock().unwrap_or_else(PoisonError::into_inner);
        if !seen.insert((region.clone(), chunk)) {
            return;
        }
        let error = match stored {
            Some((x, z)) => format!("the chunk stored there is [{x}, {z}]"),
            None => "the chunk stored there does not say its position".into(),
        };
        self.note(FailedChunk { region, chunk, load: true, used: true, error });
    }

    pub(crate) fn note_maybe_sound(&self, chunk: (i32, i32)) {
        self.maybe_sound.lock().unwrap_or_else(PoisonError::into_inner).insert(chunk);
    }

    /// Whether the last read of this chunk noted it so; forgotten, the next read says it again.
    pub(crate) fn take_maybe_sound(&self, chunk: (i32, i32)) -> bool {
        self.maybe_sound.lock().unwrap_or_else(PoisonError::into_inner).remove(&chunk)
    }

    pub(crate) fn take(&self) -> Vec<FailedChunk> {
        std::mem::take(&mut *self.noted.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Dimension and kind of the chunks of a region file of `world`:
/// `dimensions/<namespace>/<path>/<folder>/r.<x>.<z>.mca`.
fn place_of(world: &Path, region: &Path) -> (String, &'static str) {
    let folder = region.parent();
    let storage = match folder.and_then(Path::file_name).and_then(std::ffi::OsStr::to_str) {
        Some("entities") => "entities",
        Some("poi") => "poi",
        _ => "chunk",
    };
    let dimension = folder.and_then(Path::parent).and_then(|d| d.strip_prefix(world.join("dimensions")).ok());
    let mut parts = dimension.iter().flat_map(|d| d.components()).map(|c| c.as_os_str().to_string_lossy());
    let namespace = parts.next().unwrap_or_default().into_owned();
    (format!("{namespace}:{}", parts.collect::<Vec<_>>().join("/")), storage)
}

/// The entity chunks that could not be read are never written over: what they hold may still be
/// saved by hand, and the game leaves them alone too.
fn keep_unread_entities(kept: &mut HashSet<(i32, i32)>, failed: &[FailedChunk]) {
    let unread = failed.iter().filter(|f| f.load && !f.used && f.region.parent().is_some_and(|d| d.ends_with("entities")));
    kept.extend(unread.map(|f| f.chunk));
}

impl Server {
    /// Picks up the reads and writes that failed since the last call and tells the host.
    pub(crate) fn report_storage_failures(&mut self) {
        let mut failed = self.dim.failed_reads.take();
        keep_unread_entities(&mut self.too_old_entity_chunks, &failed);
        for w in &mut self.dims.parked {
            let there = w.dim.failed_reads.take();
            keep_unread_entities(&mut w.too_old_entity_chunks, &there);
            failed.extend(there);
        }
        if let Some(w) = &self.writer {
            failed.extend(w.failed.take());
        }
        self.tell_storage_failures(failed);
    }

    pub(crate) fn tell_storage_failures(&self, failed: Vec<FailedChunk>) {
        if failed.is_empty() {
            return;
        }
        let level = self.world.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let told = failed.into_iter().map(|FailedChunk { region, chunk, load, error, .. }| {
            let (dimension, storage) = place_of(&self.world, &region);
            let what = if load { "load" } else { "save" };
            eprintln!("singleplayer: failed to {what} chunk {chunk:?} ({storage}, {dimension}): {error}");
            ChunkFailure { load, level: level.clone(), dimension, storage, chunk, error }
        });
        let told: Vec<ChunkFailure> = told.collect();
        self.alerts.failures.lock().unwrap_or_else(PoisonError::into_inner).extend(told);
        self.warn_on_low_disk();
    }

    /// Less than 64 MiB left under the world: the host is told, as the game does when the world
    /// opens, after each save of a running world and after each chunk that failed.
    pub(crate) fn warn_on_low_disk(&self) {
        if crate::storage::low_disk_space(&self.world) {
            eprintln!("singleplayer: low disk space, the world may not be saved");
            self.alerts.low_disk.store(true, Ordering::Release);
        }
    }
}
