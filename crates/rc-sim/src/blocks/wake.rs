//! What a chunk does when its 8 neighbours become loaded, once, like the game: the positions the
//! generation marked are taken up (water and lava start to flow, plants without soil go), the blocks
//! the conversion of an old world marked take their shape (`upgrade_data`), then its saved ticks
//! join the queue, their delay counted from there. It happens between two ticks, frozen
//! game included, and whatever the simulation distance: only the ticks scheduled then wait for the
//! chunk to be simulated. Until then the chunk is saved with its marks and its delays as they were.

use rc_proto::nbt::Nbt;

use super::{Kind, P, flag};
use crate::server::Server;

/// Marks of a chunk compound: a list of packed positions per section, lowest first.
const MARKS: &str = "PostProcessing";

/// The chunk compound `root` holds at least one marked position.
pub(super) fn has_marked_positions(root: &Nbt) -> bool {
    let Some(Nbt::List(sections)) = root.get(MARKS) else { return false };
    sections.iter().any(|s| matches!(s, Nbt::List(l) if !l.is_empty()))
}

impl Server {
    /// Wakes the chunks whose neighbours are all there by now, in a fixed order; true if there was
    /// one. Nothing to do as long as no chunk arrived since the last call.
    pub(crate) fn wake_chunks(&mut self) -> bool {
        if !std::mem::take(&mut self.bs.chunks_arrived) || self.bs.asleep.is_empty() {
            return false;
        }
        let ready: Vec<(i32, i32)> =
            self.bs.asleep.iter().copied().filter(|&ch| self.loaded_with_neighbours(ch)).collect();
        if ready.is_empty() {
            return false;
        }
        // Blocks are written: the light computed on its own thread first.
        self.join_light(crate::light_async::Site::Adopt);
        let started = std::time::Instant::now();
        let mut marks = 0;
        for &ch in &ready {
            self.bs.asleep.remove(&ch);
            marks += self.take_up_marked_positions(ch);
            self.upgrade_marked_chunk(ch);
            let now = self.time;
            self.bs.block_ticks.wake(ch, now);
            self.bs.fluid_ticks.wake(ch, now);
        }
        if marks > 0 && rc_data::env_flag!("RUSTCRAFT_GENLOG") {
            let ms = started.elapsed().as_secs_f64() * 1e3;
            eprintln!("singleplayer: {} chunks woken, {marks} marked positions in {ms:.1} ms", ready.len());
        }
        true
    }

    /// The marked positions of `ch`, from the lowest section up and in the order they were marked
    /// (one marked twice is taken twice); how many. A fluid ticks at once, a liquid block then
    /// starts its bubble column, any other block takes the shape its six neighbours give it.
    fn take_up_marked_positions(&mut self, ch: (i32, i32)) -> usize {
        let min_y = self.dim.height.min_y;
        let marks = match self.chunks.get_mut(&ch) {
            Some(Some(c)) => take_marks(&mut c.root, ch, min_y),
            _ => return 0,
        };
        // The debug world refuses every block placed outside its generation.
        if self.wgs.is_debug(&self.dim.name) {
            return 0;
        }
        for &p in &marks {
            let s = self.get(p);
            if !self.fluid_of(s).is_empty() {
                self.fluid_tick(s, p);
            }
            if matches!(self.view().kind(s), Kind::Water | Kind::Lava) {
                self.water_block_tick(s, p);
                continue;
            }
            let shaped = self.update_from_neighbour_shapes(s, p);
            if shaped != s {
                // No neighbour update and nothing dropped. The game tells no client, the chunk
                // leaving only after this; ours may already be there.
                self.set_block(p, shaped, flag::SKIP_BE_SIDE_EFFECTS | flag::KNOWN_SHAPE | flag::CLIENTS);
            }
        }
        marks.len()
    }
}

/// The marked positions of the chunk `ch` taken out of its compound (its section lists stay,
/// empty, as the game writes them).
fn take_marks(root: &mut Nbt, ch: (i32, i32), min_y: i32) -> Vec<P> {
    let Some(Nbt::List(sections)) = crate::nbtio::get_mut(root, MARKS) else { return Vec::new() };
    let mut out = Vec::new();
    for (i, section) in sections.iter_mut().enumerate() {
        let Nbt::List(section) = section else { continue };
        let bottom = min_y + i as i32 * 16;
        out.extend(std::mem::take(section).iter().map(|v| {
            let packed = crate::loot::tag_int(v).unwrap_or(0) as i16;
            crate::generation_nbt::unpack_post(packed, ch.0, ch.1, bottom)
        }));
    }
    out
}
