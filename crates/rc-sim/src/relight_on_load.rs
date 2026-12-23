//! Light of the finished chunks saved without it (`isLightOn` absent or 0: an older world just
//! converted, cached data erased by "Optimize World"): computed when the chunk is read, before a
//! client gets it, like the game, then saved with the chunk.
//!
//! The light of a chunk depends on its 8 neighbours. The game waits for them; here the chunk is lit
//! at once with those that are there, and again each time one more arrives. Until all 8 are there it
//! is saved without the mark, and lit again the next time it is read.
//!
//! The light a neighbour was saved with does not enter the chunk, as in the game: only the light
//! computed since it was loaded does. Next to a neighbour lit by a torch or by the open sky, the
//! chunk keeps a dark seam until a block changes there. The other way, the neighbour receives what
//! now comes from the chunk (`docs/specs/anvil-world.md`, § 4.4).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hashbrown::{HashMap, HashSet};
use rayon::prelude::*;
use rc_proto::nbt::Nbt;
use rc_world::LightLayer;

use crate::chunk::Chunk;
use crate::play::implied_sky;
use crate::server::Server;

type Pos = (i32, i32);
/// Sky and block sheets of a chunk.
type Sheets = rc_light::LightSheets;

/// Side of the squares of chunks lit together: the blocks of a square and its border are unpacked
/// at once (100 chunks of 384 blocks high take 39 MB).
const SQUARE: i32 = 8;

impl Server {
    /// Lights the chunks without light that `arrived` (just put in the map) touches. A chunk already
    /// sent to a client is followed by its new light. The relight on the light thread must have been
    /// joined.
    pub(crate) fn light_unlit_chunks(&mut self, arrived: &[Pos]) {
        let mut unlit: Vec<Pos> = around(arrived).filter(|p| self.loaded(*p).is_some_and(|c| !c.light_on)).collect();
        if unlit.is_empty() {
            return;
        }
        unlit.sort_unstable();
        unlit.dedup();
        let mut changed: BTreeSet<Pos> = unlit.iter().copied().collect();
        // Among chunks that all miss their light, the blocks give it at once.
        let (among_lit, alone): (Vec<Pos>, Vec<Pos>) =
            unlit.iter().partition(|p| around(&[**p]).any(|q| self.loaded(q).is_some_and(|c| c.light_on)));
        for (p, (sky, block)) in self.full_light(&alone) {
            let Some(Some(c)) = self.chunks.get_mut(&p) else { continue };
            c.sky = sky;
            c.block = block;
        }
        changed.extend(self.light_among_lit(&among_lit));
        for p in unlit {
            let complete = around(&[p]).all(|q| self.loaded(q).is_some());
            if complete && let Some(Some(c)) = self.chunks.get_mut(&p) {
                c.light_on = true;
                crate::nbtio::set(&mut c.root, "isLightOn", Nbt::Byte(1));
                c.dirty = true;
            }
        }
        for p in changed {
            self.send_whole_light(p);
        }
    }

    /// Lights `list` one after the other, each with what enters from its neighbours; returns the
    /// neighbours that received light.
    fn light_among_lit(&mut self, list: &[Pos]) -> Vec<Pos> {
        let height = self.dim.height.sections as i32 * 16;
        let has_sky = self.dim_kind().sky;
        let mut waiting: HashSet<Pos> = list.iter().copied().collect();
        let mut brightened = Vec::new();
        for chunks in squares(list) {
            let blocks = self.unpacked(&chunks);
            for p in chunks {
                waiting.remove(&p);
                let place = |i: usize| (p.0 + i as i32 % 3 - 1, p.1 + i as i32 / 3 - 1);
                let lit = std::array::from_fn(|i| {
                    let q = place(i);
                    let c = self.loaded(q).filter(|_| !waiting.contains(&q))?;
                    let kept =
                        c.light_before.as_deref().map_or((&c.sky[..], &c.block[..]), |(sky, block)| (sky, block));
                    let read = c.light_read.then_some(kept);
                    Some(rc_light::Lit { blocks: blocks.get(&q)?, sky: &c.sky, block: &c.block, read })
                });
                let Some(own) = blocks.get(&p) else { continue };
                for (i, (sky, block)) in rc_light::light_chunk_among(&self.light, own, &lit, height, has_sky) {
                    let q = place(i);
                    let Some(Some(c)) = self.chunks.get_mut(&q) else { continue };
                    let before = (std::mem::replace(&mut c.sky, sky), std::mem::replace(&mut c.block, block));
                    if q != p {
                        if c.light_read {
                            c.light_before.get_or_insert_with(|| Box::new(before));
                        }
                        c.dirty |= c.light_on;
                        brightened.push(q);
                    }
                }
            }
        }
        brightened
    }

    /// Before a relight around `changes` (world coordinates): the light of the chunks it may change
    /// that were read with theirs and have a neighbour absent or still to be completed. Shared, not
    /// copied; [`Server::keep_light_read`] takes it back afterwards.
    pub(crate) fn light_next_to_unlit(&self, changes: &[[i32; 3]]) -> Vec<(Pos, Sheets)> {
        let mut columns: Vec<Pos> = changes.iter().map(|p| (p[0] >> 4, p[2] >> 4)).collect();
        columns.sort_unstable();
        columns.dedup();
        let mut reached: Vec<Pos> = around(&columns).collect();
        reached.sort_unstable();
        reached.dedup();
        let unlit = |p: Pos| around(&[p]).any(|q| self.loaded(q).is_none_or(|c| !c.light_on));
        reached
            .into_iter()
            .filter_map(|p| Some((p, self.loaded(p).filter(|c| c.light_read)?)))
            .filter(|&(p, _)| unlit(p))
            .map(|(p, c)| (p, (c.sky.clone(), c.block.clone())))
            .collect()
    }

    /// After that relight: what it added in these chunks is to enter the neighbour once it is lit
    /// again, so the light they were read with is set apart. Where the light went down, the game
    /// clears the cell and lets light in again: nothing there counts as read any more.
    pub(crate) fn keep_light_read(&mut self, before: &[(Pos, Sheets)]) {
        for (p, before) in before {
            let Some(Some(c)) = self.chunks.get_mut(p) else { continue };
            if same_sheets(&before.0, &c.sky) && same_sheets(&before.1, &c.block) {
                continue;
            }
            let read = c.light_before.get_or_insert_with(|| Box::new(before.clone()));
            forget_lowered(&mut read.0, &before.0, &c.sky, true);
            forget_lowered(&mut read.1, &before.1, &c.block, false);
        }
    }

    fn loaded(&self, p: Pos) -> Option<&Chunk> {
        self.chunks.get(&p).and_then(Option::as_deref)
    }

    /// Light of `list` from its blocks and those of the neighbours that are there.
    fn full_light(&self, list: &[Pos]) -> Vec<(Pos, Sheets)> {
        let height = self.dim.height.sections as i32 * 16;
        let has_sky = self.dim_kind().sky;
        let mut out = Vec::with_capacity(list.len());
        for chunks in squares(list) {
            let blocks = self.unpacked(&chunks);
            let column = |x: i32, z: i32| blocks.get(&(x, z)).map(|b| &b[..]);
            let no_scan = |_: i32, _: i32| None::<&rc_light::ColumnScan>;
            let sheets = rc_light::light_chunks(&self.light, &chunks, column, no_scan, height, has_sky);
            out.extend(chunks.into_iter().zip(sheets));
        }
        out
    }

    /// States of `chunks` and of their neighbours that are there.
    fn unpacked(&self, chunks: &[Pos]) -> HashMap<Pos, Vec<u32>> {
        let read: HashMap<Pos, &Chunk> = around(chunks).filter_map(|p| Some((p, self.loaded(p)?))).collect();
        read.into_par_iter().map(|(p, chunk)| (p, chunk.unpack_blocks())).collect()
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

fn same_sheets(a: &[LightLayer], b: &[LightLayer]) -> bool {
    a.iter().zip(b).all(|(a, b)| match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (a, b) => a.is_none() && b.is_none(),
    })
}

/// Darkens in `read` the cells whose light is lower `now` than `before`.
fn forget_lowered(read: &mut [LightLayer], before: &[LightLayer], now: &[LightLayer], sky: bool) {
    // A missing sheet as the game reads it.
    let sheet = |sheets: &[LightLayer], i: usize| match &sheets[i] {
        Some(s) => s.clone(),
        None if sky => implied_sky(sheets, i),
        None => rc_world::zero_layer(),
    };
    for i in 0..now.len() {
        let (was, is) = (sheet(before, i), sheet(now, i));
        if was == is {
            continue;
        }
        let mut kept = sheet(read, i);
        let bytes = Arc::make_mut(&mut kept);
        for ((kept, was), is) in bytes.iter_mut().zip(&was[..]).zip(&is[..]) {
            for half in [0x0f, 0xf0] {
                if is & half < was & half {
                    *kept &= !half;
                }
            }
        }
        // The missing sheets under this one go on reading what they did.
        if sky && i > 0 && read[i - 1].is_none() {
            read[i - 1] = Some(implied_sky(read, i - 1));
        }
        read[i] = Some(kept);
    }
}

/// The chunks of `list` and their neighbours, repeated where they overlap.
fn around(list: &[Pos]) -> impl Iterator<Item = Pos> + '_ {
    list.iter().flat_map(|&(x, z)| (0..9).map(move |i| (x + i % 3 - 1, z + i / 3 - 1)))
}

/// `list` by squares of chunks lit together.
fn squares(list: &[Pos]) -> impl Iterator<Item = Vec<Pos>> {
    let mut squares: BTreeMap<Pos, Vec<Pos>> = BTreeMap::new();
    for &(x, z) in list {
        squares.entry((x.div_euclid(SQUARE), z.div_euclid(SQUARE))).or_default().push((x, z));
    }
    squares.into_values()
}
