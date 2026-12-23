//! Chunks the disk failed to give: a backup program or an antivirus held the region file, too many
//! files were open, the drive did not answer. What they hold may be sound, so nothing is made nor
//! written in their place; the chunk is left empty, or without its entities, and read again every
//! [`READ_AGAIN_TICKS`] until the disk gives it. The host is told once, by the first read. The game
//! never reads again: it makes new terrain over them.

use hashbrown::HashSet;
use rc_proto::nbt::Nbt;

use crate::chunk::Skip;
use crate::loader::{Read, Unread};
use crate::server::Server;
use crate::world::Load;

/// Five seconds: such a failure lasts a moment, and reading a file that still does not open costs
/// its opening alone.
pub(crate) const READ_AGAIN_TICKS: u64 = 100;

/// Those of one world, parked with it.
#[derive(Debug, Default)]
pub(crate) struct UnreadChunks {
    /// Places left empty in the chunk map: not read, or not made because their generation reaches a
    /// chunk not read.
    pub(crate) chunks: HashSet<(i32, i32)>,
    /// Chunks whose entities were not read (`Server::too_old_entity_chunks` holds them too).
    pub(crate) entities: HashSet<(i32, i32)>,
}

impl UnreadChunks {
    fn is_empty(&self) -> bool {
        self.chunks.is_empty() && self.entities.is_empty()
    }
}

impl Server {
    /// Reads again what the disk failed to give, in every world. To be called once per tick.
    pub(crate) fn read_failed_chunks_again(&mut self) {
        if !self.tick.is_multiple_of(READ_AGAIN_TICKS) {
            return;
        }
        self.read_unread_chunks();
        let parked = self.dims.parked.iter().filter(|w| !w.unread.is_empty());
        let parked: Vec<String> = parked.map(|w| w.dim.name.clone()).collect();
        for name in parked {
            self.in_world(&name, Server::read_unread_chunks);
        }
    }

    fn read_unread_chunks(&mut self) {
        if self.unread.is_empty() {
            return;
        }
        // Those the generation is making are answered by it.
        let made = |p: &(i32, i32)| self.generator.as_ref().is_some_and(|g| g.pending.contains(p));
        let places: HashSet<(i32, i32)> = self.unread.chunks.iter().copied().filter(|p| !made(p)).collect();
        let mut list: Vec<(i32, i32)> = places.union(&self.unread.entities).copied().collect();
        list.sort_unstable();
        let mut read = Read::of(&self.dim, &list, &self.data, &self.states, usize::MAX);
        // What still fails is as it was, and was told.
        let entities_fail = |u: &Unread| u.folder == "entities" && u.why.may_pass();
        let failing: HashSet<(i32, i32)> =
            read.unread.iter().filter(|u| entities_fail(u)).map(|u| u.chunk).collect();
        let awaited = &self.unread.entities;
        read.unread.retain(|u| {
            !u.why.may_pass() && if u.folder == "entities" { awaited } else { &places }.contains(&u.chunk)
        });
        read.chunks.retain(|(p, l)| places.contains(p) && !matches!(l, Load::Unreadable(e) if e.may_pass()));
        read.poi.retain(|(p, _)| places.contains(p));
        read.entities.retain(|(p, _)| awaited.contains(p) && !failing.contains(p));
        read.too_old_entities.retain(|p| awaited.contains(p));
        if read.chunks.is_empty() && read.entities.is_empty() {
            return;
        }
        let entities: Vec<(i32, i32)> = read.entities.iter().map(|(p, _)| *p).collect();
        self.adopt_read(&entities, read);
    }

    /// What the read `l` of chunk `p` changes to the places left empty; true when it fills one, or
    /// leaves it empty for good.
    pub(crate) fn settle_unread_chunk(&mut self, p: (i32, i32), l: &Load) -> bool {
        match l {
            Load::Unreadable(e) if e.may_pass() => {
                self.unread.chunks.insert(p);
                false
            }
            // The generation answers for it.
            Load::Absent | Load::Skipped(Skip::NotFull(_)) if self.generator.is_some() => false,
            _ => self.unread.chunks.remove(&p),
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
    /// tells, and what the entity file holds is not to be written over.
    pub(crate) fn note_unread(&mut self, unread: &[Unread]) {
        for u in unread {
            if u.folder == "entities" {
                self.too_old_entity_chunks.insert(u.chunk);
                if u.why.may_pass() {
                    self.unread.entities.insert(u.chunk);
                }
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
