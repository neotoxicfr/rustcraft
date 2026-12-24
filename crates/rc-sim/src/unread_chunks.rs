//! Chunks the disk failed to give: a backup program or an antivirus held the region file, too many
//! files were open, the drive did not answer. What they hold may be sound, so nothing is made nor
//! written in their place; the chunk is left empty, or without its entities, and read again until the
//! disk gives it. The host is told once, by the first read. The game never reads again: it makes new
//! terrain over them.
//!
//! A drive that fails may take seconds to say so: they are read by a thread of their own, never by
//! the server's, one attempt at a time. An attempt reads the folder that failed alone, a few chunks
//! of one region file, and stops at the first failure; each file has its own waits, longer and longer
//! while it gives nothing.

use std::thread::JoinHandle;

use hashbrown::{HashMap, HashSet};
use rc_proto::nbt::Nbt;

use crate::loader::{Read, Unread};
use crate::region::Unreadable;
use crate::server::Server;
use crate::states::States;
use crate::world::{Dimension, Load, LoadPlan};

/// Ticks before the first attempt, doubled after each one that gives nothing: such a failure often
/// lasts a moment.
pub(crate) const FIRST_WAIT: u64 = 100;
/// The longest wait between two attempts (2 min 40 s).
pub(crate) const LONGEST_WAIT: u64 = 32 * FIRST_WAIT;
/// Chunks of one attempt, adopted in the same tick.
pub(crate) const BATCH: usize = crate::loader::SLICE;

/// A region file: its folder (`region`, `entities`) and its coordinates.
type File = (&'static str, (i32, i32));

/// When something is tried again.
#[derive(Debug, Default)]
struct Retry {
    next: u64,
    wait: u64,
    /// The chunk that failed last: the next attempt starts after it, so that one bad sector does not
    /// keep the others of the file away.
    after: Option<(i32, i32)>,
}

impl Retry {
    fn first(tick: u64) -> Retry {
        Retry { next: tick + FIRST_WAIT, wait: FIRST_WAIT, after: None }
    }

    fn gave_nothing(&mut self, tick: u64) {
        self.wait = (2 * self.wait).min(LONGEST_WAIT);
        self.next = tick + self.wait;
    }
}

/// Those of one world, parked with it.
#[derive(Debug, Default)]
pub(crate) struct UnreadChunks {
    /// Places left empty in the chunk map: their blocks were not read.
    pub(crate) chunks: HashSet<(i32, i32)>,
    /// Chunks whose entities were not read (`Server::too_old_entity_chunks` holds them too).
    pub(crate) entities: HashSet<(i32, i32)>,
    /// Those of `chunks` whose points of interest were not read either: read with the blocks.
    poi: HashSet<(i32, i32)>,
    files: HashMap<File, Retry>,
    /// Places left empty because their generation reaches a chunk not read: asked for again.
    pub(crate) refused: HashSet<(i32, i32)>,
    ask: Retry,
}

impl UnreadChunks {
    fn disk_failed(&mut self, folder: &'static str, p: (i32, i32), tick: u64) {
        if folder == "entities" { &mut self.entities } else { &mut self.chunks }.insert(p);
        self.files.entry((folder, (p.0 >> 5, p.1 >> 5))).or_insert_with(|| Retry::first(tick));
    }

    /// The generation refuses `p` for now; true when it already did.
    pub(crate) fn generation_refused(&mut self, p: (i32, i32), tick: u64) -> bool {
        let known = !self.refused.insert(p);
        if !known {
            if self.refused.len() == 1 {
                self.ask = Retry::first(tick);
            }
            self.ask_soon(tick);
        }
        known
    }

    /// Something changed: those refused are asked for again without a long wait.
    fn ask_soon(&mut self, tick: u64) {
        self.ask = Retry { next: self.ask.next.min(tick + FIRST_WAIT), ..Retry::first(tick) };
    }

    /// The place `p` is settled; true when it was left empty so far.
    pub(crate) fn settled(&mut self, p: (i32, i32), tick: u64) -> bool {
        self.poi.remove(&p);
        let refused = self.refused.remove(&p);
        if refused {
            self.ask_soon(tick);
        }
        self.chunks.remove(&p) || refused
    }

    /// The file whose turn came first.
    fn due(&self, tick: u64) -> Option<(u64, File)> {
        self.files.iter().filter(|(_, r)| r.next <= tick).map(|(f, r)| (r.next, *f)).min()
    }

    /// What the next attempt on `file` reads.
    fn batch(&self, file: File) -> Vec<(i32, i32)> {
        let of_folder = if file.0 == "entities" { &self.entities } else { &self.chunks };
        let mut list: Vec<(i32, i32)> =
            of_folder.iter().copied().filter(|p| (p.0 >> 5, p.1 >> 5) == file.1).collect();
        list.sort_unstable();
        let after = self.files.get(&file).and_then(|r| r.after);
        let start = list.partition_point(|p| Some(*p) <= after);
        list.rotate_left(start);
        list.truncate(BATCH);
        list
    }
}

/// What an attempt gave.
struct Answer {
    /// Chunks that are no longer unread: given, or known to be out of reach for good.
    given: Vec<(i32, i32)>,
    read: Read,
    /// The chunk the disk failed to give once more, those after it were not tried.
    failed: Option<(i32, i32)>,
}

/// The attempt under way.
pub(crate) struct Attempt {
    world: String,
    file: File,
    thread: Option<JoinHandle<Answer>>,
}

impl Attempt {
    fn start(server: &Server, dim: &Dimension, unread: &UnreadChunks, file: File, list: Vec<(i32, i32)>) -> Attempt {
        let world = dim.name.clone();
        let (dim, data, states) = (dim.clone(), server.data.clone(), server.states.clone());
        let with_poi: HashSet<(i32, i32)> = list.iter().copied().filter(|p| unread.poi.contains(p)).collect();
        let work = move || read_batch(&dim, file.0, &list, &with_poi, &data, &states);
        let thread = std::thread::Builder::new().name("solo-reread".into()).spawn(work);
        Attempt { world, file, thread: thread.ok() }
    }

    pub(crate) fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Attempt {
    /// The world closes: the region files are no longer read once this returns.
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn read_batch(
    dim: &Dimension,
    folder: &'static str,
    list: &[(i32, i32)],
    with_poi: &HashSet<(i32, i32)>,
    data: &rc_data::VersionData,
    states: &States,
) -> Answer {
    let plan = LoadPlan::from_switches();
    let raw = |sub, p| dim.load_raw_split_with(sub, &[p], 1, plan).pop().map_or(Ok(None), |(_, raw)| raw);
    let (mut chunks, mut entities, mut poi) = (Vec::new(), Vec::new(), Vec::new());
    let (mut given, mut failed) = (Vec::new(), None);
    if let Some(&p) = list.first() {
        // A file kept open on a drive that went away stays dead once the drive is back.
        dim.region_files.forget(&dim.region_path(folder, p));
    }
    for &p in list {
        let gave = if folder == "entities" {
            let read = raw(folder, p);
            let gave = !matches!(&read, Err(e) if e.may_pass());
            if gave {
                entities.push((p, read));
            }
            gave
        } else {
            let load = dim.load_split_with(&[p], data, states, 1, plan).pop().map_or(Load::Absent, |(_, load)| load);
            let gave = !matches!(&load, Load::Unreadable(e) if e.may_pass());
            if gave {
                chunks.push((p, load));
                // Not given either: told by the first read, found again from the blocks.
                poi.extend(with_poi.get(&p).map(|_| (p, raw("poi", p))).filter(|(_, r)| !matches!(r, Err(e) if e.may_pass())));
            }
            gave
        };
        if !gave {
            failed = Some(p);
            break;
        }
        given.push(p);
    }
    Answer { given, read: Read::assembled(dim, chunks, entities, poi), failed }
}

impl Unread {
    /// The entity file holds something for this chunk that is not to be written over: all it could
    /// not give, unless nothing can be got from it any more (stream cut short or gone), the game
    /// then writes the chunk anew.
    pub(crate) fn keeps_entities(&self) -> bool {
        self.folder == "entities" && !matches!(self.why, Unreadable::Truncated | Unreadable::NoExternal)
    }
}

impl Server {
    /// Reads again what the disk failed to give, in every world. To be called once per tick: it
    /// adopts what the attempt under way gave, and starts the next one when its time has come.
    pub(crate) fn read_failed_chunks_again(&mut self) {
        if let Some(mut attempt) = self.rereading.take_if(|a| a.finished()) {
            let answer = attempt.thread.take().and_then(|t| t.join().ok());
            let world = std::mem::take(&mut attempt.world);
            self.in_world(&world, |s| s.adopt_answer(attempt.file, answer));
        }
        let tick = self.tick;
        let asks = |u: &UnreadChunks| !u.refused.is_empty() && u.ask.next <= tick;
        if asks(&self.unread) {
            self.ask_for_refused_chunks();
        }
        let parked: Vec<String> =
            self.dims.parked.iter().filter(|w| asks(&w.unread)).map(|w| w.dim.name.clone()).collect();
        for name in parked {
            self.in_world(&name, Server::ask_for_refused_chunks);
        }
        if self.rereading.is_none() {
            self.rereading = self.next_attempt();
        }
    }

    fn next_attempt(&mut self) -> Option<Attempt> {
        loop {
            let worlds = std::iter::once(&self.unread).chain(self.dims.parked.iter().map(|w| &w.unread));
            let due = worlds.enumerate().filter_map(|(i, u)| u.due(self.tick).map(|(next, file)| (next, i, file)));
            let (_, i, file) = due.min()?;
            let (dim, unread) = match i.checked_sub(1).map(|i| &self.dims.parked[i]) {
                Some(w) => (&w.dim, &w.unread),
                None => (&self.dim, &self.unread),
            };
            let list = unread.batch(file);
            if !list.is_empty() {
                return Some(Attempt::start(self, dim, unread, file, list));
            }
            // All of it came back.
            let unread = match i.checked_sub(1) {
                Some(i) => &mut self.dims.parked[i].unread,
                None => &mut self.unread,
            };
            unread.files.remove(&file);
        }
    }

    /// `answer`: `None` when the thread did not start or died.
    fn adopt_answer(&mut self, file: File, answer: Option<Answer>) {
        let (given, failed) = match answer {
            Some(Answer { mut given, mut read, failed }) => {
                let awaited = if file.0 == "entities" { &self.unread.entities } else { &self.unread.chunks };
                given.retain(|p| awaited.contains(p));
                if !given.is_empty() {
                    read.retain(&given.iter().copied().collect());
                    let entities: Vec<(i32, i32)> = read.entities.iter().map(|(p, _)| *p).collect();
                    self.adopt_read(&entities, read);
                }
                (!given.is_empty(), failed)
            }
            None => (false, None),
        };
        let tick = self.tick;
        let Some(retry) = self.unread.files.get_mut(&file) else { return };
        if !given {
            retry.gave_nothing(tick);
            retry.after = failed;
        } else if failed.is_some() {
            *retry = Retry { after: failed, ..Retry::first(tick) };
        } else {
            // The file is readable again: the rest at once, and what was refused next to it.
            *retry = Retry { next: tick, ..Retry::first(tick) };
            self.unread.ask.next = tick;
        }
    }

    fn ask_for_refused_chunks(&mut self) {
        self.unread.ask.gave_nothing(self.tick);
        let mut list: Vec<(i32, i32)> = self.unread.refused.iter().copied().collect();
        list.sort_unstable();
        // Before the request: the batch it starts lights its chunks with the current blocks.
        self.send_block_changes_to_generator();
        self.want_generated(list);
    }

    /// What the read `l` of chunk `p` changes to the places left empty; true when it fills one, or
    /// leaves it empty for good.
    pub(crate) fn settle_unread_chunk(&mut self, p: (i32, i32), l: &Load) -> bool {
        match l {
            Load::Unreadable(e) if e.may_pass() => {
                self.unread.disk_failed("region", p, self.tick);
                false
            }
            // The generation answers for it.
            l if l.is_made_again() && self.generator.is_some() => {
                if self.unread.settled(p, self.tick) {
                    self.unread.generation_refused(p, self.tick);
                }
                false
            }
            _ => self.unread.settled(p, self.tick),
        }
    }

    /// The entities of chunk `p`, not read so far, now are: they will be adopted as those of a chunk
    /// just loaded, and saved again. Returns those that came there in the meantime.
    pub(crate) fn settle_unread_entities(&mut self, p: (i32, i32)) -> Option<Vec<(i32, Nbt)>> {
        if !self.unread.entities.remove(&p) {
            return None;
        }
        self.too_old_entity_chunks.remove(&p);
        self.mobs.adopted.remove(&p);
        self.proj.adopted.remove(&p);
        self.carts.adopted.remove(&p);
        self.deco.adopted.remove(&p);
        Some(self.entities.remove(&p).unwrap_or_default())
    }

    /// Entities that came in chunk `p` before its own were read, kept beside them. No save wrote
    /// them: the next one does.
    pub(crate) fn keep_beside(&mut self, p: (i32, i32), come_since: Vec<(i32, Nbt)>) {
        if !come_since.is_empty() {
            self.entities.entry(p).or_default().extend(come_since);
            self.life.drop_chunks.insert(p);
        }
    }

    /// Chunks just read that a folder holds and could not give: the host is told of those the game
    /// tells, and what the entity file holds is not to be written over ([`Unread::keeps_entities`]).
    pub(crate) fn note_unread(&mut self, unread: &[Unread]) {
        for u in unread {
            if u.folder == "entities" {
                if u.keeps_entities() {
                    self.too_old_entity_chunks.insert(u.chunk);
                }
                if u.why.may_pass() {
                    self.unread.disk_failed("entities", u.chunk, self.tick);
                }
            } else if u.folder == "poi" && u.why.may_pass() && self.unread.chunks.contains(&u.chunk) {
                self.unread.poi.insert(u.chunk);
            }
            if !u.why.counts_as_absent() {
                self.dim.note_failed_read(u.folder, u.chunk, u.why.to_string());
            }
        }
    }

    /// Chunks that players of this world were taken to have, empty or without their entities: they
    /// leave with the next ones.
    pub(crate) fn send_again(&mut self, list: &[(i32, i32)]) {
        let here = self.dim.name.as_str();
        let guests = self.lan.iter_mut().flat_map(|l| &mut l.guests).filter_map(|g| g.ctx.as_deref_mut());
        let others = guests.map(|c| (&c.client_world, &mut c.sent, &mut c.queue));
        for (world, sent, queue) in others.chain([(&self.client_world, &mut self.sent, &mut self.queue)]) {
            if world == here {
                queue.extend(list.iter().filter(|p| sent.remove(*p)));
            }
        }
    }
}
