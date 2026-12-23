//! Light of the finished chunks saved without it (`isLightOn` absent or 0: an older world just
//! converted, cached data erased by "Optimize World"): computed when the chunk is read, before a
//! client gets it, like the game, then saved with the chunk.
//!
//! The light of a chunk depends on its 8 neighbours. The game waits for them; here the chunk is lit
//! at once with those that are there, and again each time one more arrives. Until all 8 are there it
//! is saved without the mark, and lit again the next time it is read.
//!
//! A neighbour that had its light receives what now comes from the chunk, as in the game. The game
//! does not send the light of such a neighbour the other way (`docs/specs/anvil-world.md`, § 4.4).

use hashbrown::{HashMap, HashSet};
use rayon::prelude::*;
use rc_proto::nbt::Nbt;
use rc_world::{LIGHT_BYTES, LightLayer};

use crate::chunk::Chunk;
use crate::server::Server;

type Pos = (i32, i32);
/// Sky and block sheets of a chunk.
type Sheets = (Vec<LightLayer>, Vec<LightLayer>);

/// Side of the squares of chunks lit together: the blocks of a square and its border are unpacked
/// at once (100 chunks of 384 blocks high take 39 MB).
const SQUARE: i32 = 8;

impl Server {
    /// Lights the chunks without light that `arrived` (just put in the map) touches. A chunk already
    /// sent to a client is followed by its new light. `generated`: they come from the generator,
    /// lit with the blocks of their neighbours. The relight on the light thread must have been joined.
    pub(crate) fn light_unlit_chunks(&mut self, arrived: &[Pos], generated: bool) {
        let mut unlit: Vec<Pos> = around(arrived).filter(|p| self.loaded(*p).is_some_and(|c| !c.light_on)).collect();
        if unlit.is_empty() {
            return;
        }
        unlit.sort_unstable();
        unlit.dedup();
        for (p, (sky, block)) in self.full_light(&unlit) {
            let complete = around(&[p]).all(|q| self.loaded(q).is_some());
            let Some(Some(c)) = self.chunks.get_mut(&p) else { continue };
            c.sky = sky;
            c.block = block;
            if complete {
                c.light_on = true;
                crate::nbtio::set(&mut c.root, "isLightOn", Nbt::Byte(1));
                c.dirty = true;
            }
            self.send_whole_light(p);
        }
        // Their neighbours that had light: only what comes in more.
        let done: HashSet<Pos> = unlit.iter().copied().collect();
        let mut beside: Vec<Pos> = around(&unlit)
            .filter(|p| !done.contains(p) && !(generated && arrived.contains(p)))
            .filter(|p| self.loaded(*p).is_some_and(|c| c.light_on))
            .collect();
        beside.sort_unstable();
        beside.dedup();
        for (p, (sky, block)) in self.full_light(&beside) {
            let Some(Some(c)) = self.chunks.get_mut(&p) else { continue };
            if brighten(&mut c.sky, &sky, true) | brighten(&mut c.block, &block, false) {
                c.dirty = true;
                self.send_whole_light(p);
            }
        }
    }

    fn loaded(&self, p: Pos) -> Option<&Chunk> {
        self.chunks.get(&p).and_then(Option::as_deref)
    }

    /// Light of `list` from its blocks and those of the neighbours that are there.
    fn full_light(&self, list: &[Pos]) -> Vec<(Pos, Sheets)> {
        let height = self.dim.height.sections as i32 * 16;
        let has_sky = self.dim_kind().sky;
        let mut squares: std::collections::BTreeMap<Pos, Vec<Pos>> = Default::default();
        for &(x, z) in list {
            squares.entry((x.div_euclid(SQUARE), z.div_euclid(SQUARE))).or_default().push((x, z));
        }
        let mut out = Vec::with_capacity(list.len());
        for chunks in squares.into_values() {
            let read: HashMap<Pos, &Chunk> = around(&chunks).filter_map(|p| Some((p, self.loaded(p)?))).collect();
            let blocks: HashMap<Pos, Vec<u32>> =
                read.into_par_iter().map(|(p, chunk)| (p, chunk.unpack_blocks())).collect();
            let column = |x: i32, z: i32| blocks.get(&(x, z)).map(|b| &b[..]);
            let no_scan = |_: i32, _: i32| None::<&rc_light::ColumnScan>;
            let sheets = rc_light::light_chunks(&self.light, &chunks, column, no_scan, height, has_sky);
            out.extend(chunks.into_iter().zip(sheets));
        }
        out
    }

    /// The whole light of chunk `p` sent to the players who hold it.
    pub(crate) fn send_whole_light(&mut self, p: Pos) {
        let holders = self.holders_of_chunk(p);
        if holders.is_empty() {
            return;
        }
        let Some(c) = self.loaded(p) else { return };
        let light = Box::new(crate::server::light_data(&c.sky, &c.block, self.light_opts.sections));
        // Sent before the next broadcast: a packet of this column still waiting there is older and
        // would bring stale sections back over this one.
        self.drop_pending_light_update(p.0, p.1);
        self.to_audience(holders, || {
            let _ = self.send(rc_client::Event::LightUpdate { x: p.0, z: p.1, light });
        });
    }
}

/// The chunks of `list` and their neighbours, repeated where they overlap.
fn around(list: &[Pos]) -> impl Iterator<Item = Pos> + '_ {
    list.iter().flat_map(|&(x, z)| (0..9).map(move |i| (x + i % 3 - 1, z + i / 3 - 1)))
}

/// Raises each cell of `kept` to its level in `computed`; true if one changed. A missing sheet reads
/// as the game reads it: dark for the blocks' light, the sheet above for the sky's.
fn brighten(kept: &mut [LightLayer], computed: &[LightLayer], sky: bool) -> bool {
    let mut changed = false;
    for i in 0..kept.len().min(computed.len()) {
        let Some(new) = &computed[i] else { continue };
        let old = match &kept[i] {
            Some(old) => old.clone(),
            None if sky => crate::play::implied_sky(kept, i),
            None => rc_world::zero_layer(),
        };
        let mut merged = [0; LIGHT_BYTES];
        for ((m, &a), &b) in merged.iter_mut().zip(old.iter()).zip(new.iter()) {
            *m = (a & 0x0f).max(b & 0x0f) | (a & 0xf0).max(b & 0xf0);
        }
        if merged != *old {
            kept[i] = Some(std::sync::Arc::new(merged));
            changed = true;
        }
    }
    changed
}
