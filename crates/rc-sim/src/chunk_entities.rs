//! Entities a chunk brings itself, beside those of its entity file: a world of 1.16.5 or older kept
//! them in the chunk, an unfinished chunk still does, and a structure places some. The game adds
//! them when the chunk becomes full, before it reads the entity file, and never writes a full chunk
//! with them: they join the entity file at the next save.

use hashbrown::HashSet;
use rc_proto::nbt::Nbt;

use crate::nbtio::{remove, uuid};
use crate::server::Server;

/// Those of `list` that are none of `first`: of two entities with the same UUID, the game keeps the
/// one it reads first.
pub(crate) fn not_among<'a>(first: &[Nbt], list: &'a [Nbt]) -> impl Iterator<Item = &'a Nbt> {
    let known: HashSet<u128> = first.iter().filter_map(|e| uuid(e.get("UUID"))).collect();
    list.iter().filter(move |e| known.is_empty() || uuid(e.get("UUID")).is_none_or(|u| !known.contains(&u)))
}

impl Server {
    /// The entities the full chunk `p` holds, taken out of it: both are saved again, the chunk
    /// without them, its entity file with them. A chunk that is never written back (unknown
    /// identifiers) gives them only as long as that file has nothing for it (`in_folder`): they
    /// would otherwise come back at each opening.
    pub(crate) fn take_entities_in_chunk(&mut self, p: (i32, i32), in_folder: bool) -> Vec<Nbt> {
        let Some(Some(c)) = self.chunks.get_mut(&p) else { return Vec::new() };
        let mut list = crate::chunk_disk::take_list(&mut c.root, "entities");
        remove(&mut c.root, "entities");
        list.retain(|e| matches!(e, Nbt::Compound(_)));
        if list.is_empty() || (c.lossy && in_folder) {
            return Vec::new();
        }
        c.dirty = true;
        self.life.drop_chunks.insert(p);
        list
    }

    /// `list` as the game holds it once read, each entity with its identifier. Lightning bolts,
    /// written by an older Rustcraft, are left out.
    pub(crate) fn entities_read<'a>(&mut self, list: impl Iterator<Item = &'a Nbt>) -> Vec<(i32, Nbt)> {
        let mut list: Vec<(i32, Nbt)> = list
            .filter(|e| !crate::mobs::mounts::trap::is_lightning_bolt(e))
            .map(|e| {
                self.next_entity += 1;
                (self.next_entity, e.clone())
            })
            .collect();
        // Displays, interactions and markers as the game holds them once read.
        for (_, e) in &mut list {
            self.join_teams_of_compound(e);
            if let Some(normal) = self.normalized_still_entity(e) {
                *e = normal;
            }
        }
        list
    }

    /// The entities chunk `p` brings once those of its entity file live: they come to life beside
    /// them, except one that is in the world already. They exist nowhere else on the disk: the next
    /// save writes them, even if nothing else changes in that chunk.
    pub(crate) fn adopt_entities_beside(&mut self, p: (i32, i32), mut list: Vec<Nbt>) {
        list.retain(|e| uuid(e.get("UUID")).is_none_or(|u| u == 0 || self.ent_by_uuid(u).is_none()));
        if list.is_empty() {
            return;
        }
        let list = self.entities_read(list.iter());
        // Without adoption so far, the coming one takes the decorations.
        if self.deco.adopted.contains(&p) {
            for (id, e) in &list {
                self.deco_register(*id, e);
            }
        }
        self.entities.entry(p).or_default().extend(list);
        self.life.drop_chunks.insert(p);
        for adopted in [&mut self.mobs.adopted, &mut self.proj.adopted, &mut self.carts.adopted] {
            adopted.remove(&p);
        }
        let one = [p];
        self.adopt_items(&one);
        self.adopt_mobs(&one);
        self.adopt_projectiles(&one);
        self.adopt_carts(&one);
    }
}
