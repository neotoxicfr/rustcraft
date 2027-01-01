//! F3 views of the chunks the integrated server holds (`debug-f3.md` § 8): texts floating over the
//! chunks around the camera (`visualize_chunks_on_server`), and the map of the F3 screen
//! (`chunk_load_status`). The server's side is `rc_sim::debug_chunks`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rc_sim::debug_chunks::{ChunkView, DebugChunks, FULL, ServerChunk, Use};
use rc_sim::prep::Status;

use super::{DebugLines, Rel, Scene};
use crate::App;
use crate::gui::Gui;

/// Chunks each way around the camera with a text over them, and chunks each way on the map.
const LABEL_RADIUS: i32 = 12;
const MAP_RADIUS: i32 = 27;
/// Age at which the snapshot of the texts is taken again.
const SNAPSHOT: Duration = Duration::from_secs(3);

/// Chunks the client held when the texts were last refreshed.
pub(super) struct Snapshot {
    taken: Instant,
    chunks: Vec<((i32, i32), bool)>,
}

/// Lines over a chunk: whether the client has it, then, once the server has answered, its level, the
/// status it reached, the status of the chunk itself and what may happen in it.
pub(super) fn chunk_text(on_client: bool, server: Option<Option<ServerChunk>>) -> String {
    let mut text = String::from(if on_client { "Client: " } else { "Client: 0n/a" });
    let Some(held) = server else { return text };
    let Some(chunk) = held else { return text + "\nServer: null" };
    text += &format!("\nServer: {}", chunk.level);
    for (tag, status) in [("St", chunk.status), ("Ch", chunk.stored)] {
        if let Some(status) = status {
            text += &format!("\n{tag}: §{}{}§r", status as u8, status_name(status));
        }
    }
    let (rank, state) = match chunk.level {
        ..FULL_BLOCKS => (3, "ENTITY_TICKING"),
        FULL_BLOCKS => (2, "BLOCK_TICKING"),
        FULL => (1, "FULL"),
        _ => (0, "INACCESSIBLE"),
    };
    text + &format!("\n§{rank}{state}§r")
}

/// Level of the chunks whose blocks tick but not the entities.
const FULL_BLOCKS: i32 = FULL - 1;

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Empty => "minecraft:empty",
        Status::StructureStarts => "minecraft:structure_starts",
        Status::StructureReferences => "minecraft:structure_references",
        Status::NoiseBiomes => "minecraft:noise_biomes",
        Status::Biomes => "minecraft:biomes",
        Status::Terrain => "minecraft:terrain",
        Status::Features => "minecraft:features",
        Status::InitializeLight => "minecraft:initialize_light",
        Status::Light => "minecraft:light",
        Status::Spawn => "minecraft:spawn",
        Status::Full => "minecraft:full",
    }
}

/// Texts over the chunks around the camera: a snapshot every three seconds, of the client's chunks at
/// once and of the server's when it answers. Without an integrated server, nothing.
pub(super) fn labels(
    lines: &mut DebugLines,
    gui: &mut Gui,
    queue: &wgpu::Queue,
    s: &Scene<'_>,
    rel: &Rel,
    now: Instant,
) {
    let Some((server, dim)) = s.server_chunks else {
        lines.cache.chunks = None;
        return;
    };
    let snapshot = match lines.cache.chunks.take() {
        Some(kept) if now.duration_since(kept.taken) <= SNAPSHOT => kept,
        _ => take_snapshot(s, server, dim, now),
    };
    let answer = server.answer(Use::Labels, dim);
    for &((x, z), on_client) in &snapshot.chunks {
        let text = chunk_text(on_client, answer.as_deref().map(|view| view.get((x, z))));
        for (line, k) in text.lines().zip(0u8..) {
            let y = s.eye[1] * 0.85 - 2.0 * f64::from(k);
            let at = rel.p([f64::from(x * 16 + 8), y, f64::from(z * 16 + 8)]);
            lines.front_text(gui, queue, at, line, 0xFFFF_FFFF, 2.4);
        }
    }
    lines.cache.chunks = Some(snapshot);
}

fn take_snapshot(s: &Scene<'_>, server: &DebugChunks, dim: &str, now: Instant) -> Snapshot {
    let (cx, cz) = ((s.eye[0].floor() as i32) >> 4, (s.eye[2].floor() as i32) >> 4);
    // The texts of the server wait for its new answer.
    server.forget(Use::Labels);
    server.ask(Use::Labels, dim, (cx, cz), LABEL_RADIUS);
    let around = |c: i32| c - LABEL_RADIUS..=c + LABEL_RADIUS;
    let chunks = around(cx).flat_map(|x| around(cz).map(move |z| (x, z)));
    Snapshot { taken: now, chunks: chunks.map(|c| (c, s.grid.get(c.0, c.1).is_some())).collect() }
}

/// Side of a chunk on the map, and from one chunk to the next.
const CELL: i32 = 3;
const STEP: i32 = CELL + 2;

/// Side of the map of the chunks within `radius` of the player's.
pub(crate) fn map_side(radius: i32) -> i32 {
    (2 * radius + 1) * STEP - 1
}

/// Map of the F3 screen, top left corner at (x, y): one cell of 3 pixels per chunk, two pixels
/// apart, over a red mark at the player's chunk.
pub(crate) fn draw_map(gui: &mut Gui, x: i32, y: i32, map: &ChunkView) {
    let half = map_side(map.radius) / 2;
    let (middle_x, middle_y) = (x + half, y + half);
    let total = (2 * map.radius + 1) * STEP - 2;
    let mark = STEP / 2 + 1;
    let mut square = |x: i32, y: i32, side: i32, color: u32| {
        gui.fill(x as f32, y as f32, (x + side) as f32, (y + side) as f32, color);
    };
    square(middle_x - mark, middle_y - mark, 2 * mark, 0xFFFF_0000);
    for column in 0..=2 * map.radius {
        for row in 0..=2 * map.radius {
            let chunk = (map.center.0 - map.radius + column, map.center.1 - map.radius + row);
            let status = map.get(chunk).and_then(|c| c.status);
            let (x, y) = (middle_x - total / 2 + column * STEP, middle_y - total / 2 + row * STEP);
            square(x, y, CELL, crate::front::status_color(status));
        }
    }
}

impl App {
    /// Map of the F3 screen: the chunks the integrated server holds around the player (last answer;
    /// asked again every frame the entry shows).
    pub(crate) fn debug_chunk_map(&self) -> Option<Arc<ChunkView>> {
        let solo = self.solo.as_ref()?;
        let chunk = |v: f64| (v.floor() as i32) >> 4;
        let center = (chunk(self.player.pos[0]), chunk(self.player.pos[2]));
        solo.debug_chunks.ask(Use::Map, &self.dimension, center, MAP_RADIUS);
        solo.debug_chunks.answer(Use::Map, &self.dimension)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whole text over a chunk: loaded in full, on its way, missing from the server or from the
    /// client, server not answered yet.
    /// The rank of the last status has two digits, like in the game: the second one is shown.
    #[test]
    fn chunk_text_of_each_level() {
        let chunk = |level, status, stored| Some(Some(ServerChunk { level, status, stored }));
        let full = Some(Status::Full);
        assert_eq!(
            chunk_text(true, chunk(31, full, full)),
            "Client: \nServer: 31\nSt: §10minecraft:full§r\nCh: §10minecraft:full§r\n§3ENTITY_TICKING§r"
        );
        let state = |level| chunk_text(true, chunk(level, None, None));
        assert_eq!(state(32), "Client: \nServer: 32\n§2BLOCK_TICKING§r");
        assert_eq!(state(33), "Client: \nServer: 33\n§1FULL§r");
        let light = Some(Status::InitializeLight);
        assert_eq!(
            chunk_text(false, chunk(34, light, full)),
            "Client: 0n/a\nServer: 34\nSt: §7minecraft:initialize_light§r\nCh: §10minecraft:full§r\n§0INACCESSIBLE§r"
        );
        assert_eq!(chunk_text(true, Some(None)), "Client: \nServer: null");
        assert_eq!(chunk_text(false, None), "Client: 0n/a");
    }

    /// The colours of the text survive the colour of the whole.
    #[test]
    fn coloured_glyphs_keep_their_colour() {
        let half_green = 0x8000_ff00;
        assert_eq!(super::super::tinted(u32::MAX, half_green), half_green);
        assert_eq!(super::super::tinted(0xffaa_0000, half_green), 0x80aa_0000);
    }
}
