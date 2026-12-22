//! The open sky above the top of the world lights the top cell of a stack that has no sky source
//! (`docs/specs/lighting.md`, stable rule: a cell below the source height takes the best of its
//! neighbours minus its opacity, and the cell above the world is a source). Expected values here
//! are worked out by hand from that rule, not from the frozen copy, which shares the rule.

use super::*;
use crate::reference;

const HEIGHT: i32 = 96;
const STONE: u32 = 1;
const LEAVES: u32 = 2;
/// Attenuation 0 but a full face: closes the passage like stone, without dimming.
const PANE: u32 = 3;

fn tables() -> LightTables {
    const F: [u64; 4] = [u64::MAX; 4];
    LightTables::from_parts(vec![0; 4], vec![0, 15, 1, 0], vec![0, 1, 0, 1], vec![[[0; 4]; 6], [F; 6]])
}

/// Nine columns, all air except the layer `y = HEIGHT - 1`, which holds `top` (air: none).
fn columns(top: u32) -> Vec<Vec<u32>> {
    (0..9)
        .map(|_| {
            let mut col = vec![0u32; (HEIGHT as usize) << 8];
            for cell in &mut col[(HEIGHT as usize - 1) << 8..] {
                *cell = top;
            }
            col
        })
        .collect()
}

/// Every switch combination worth telling apart: the old path, the new one on the property grid
/// with each of its filters on and off, and the new one without the grid.
fn all_opts() -> Vec<FullOpts> {
    let all = FullOpts::ALL;
    vec![
        FullOpts::OLD,
        all,
        FullOpts { property_grid: false, ..all },
        FullOpts { sky_seed_filter: false, ..all },
        FullOpts { skip_depths: false, ..all },
        FullOpts { skip: false, skip_depths: false, ..all },
        FullOpts { occlusion_table: false, queue_directions: false, ..all },
    ]
}

/// Sky level of cell `(x, y, z)` of the central chunk (no sheet: full sky above the terrain).
fn sky_at(sheets: &LightSheets, x: usize, y: usize, z: usize) -> u8 {
    match &sheets.0[y / 16 + 1] {
        None => 15,
        Some(sheet) => {
            let i = ((y % 16) << 8) | (z << 4) | x;
            sheet[i >> 1] >> ((i & 1) * 4) & 15
        }
    }
}

/// Every way the engine lights the chunk, with a name for the failure message.
fn lit_every_way(t: &LightTables, cols: &[Vec<u32>]) -> Vec<(String, LightSheets)> {
    let refs: Columns = std::array::from_fn(|i| Some(cols[i].as_slice()));
    let scans: Vec<ColumnScan> = cols.iter().map(|c| scan_column(t, c, HEIGHT)).collect();
    let scanned: Scans = std::array::from_fn(|i| Some(&scans[i]));
    let mut out = vec![("frozen copy".to_string(), reference::light_chunk(t, refs, HEIGHT, true))];
    for o in all_opts() {
        out.push((format!("{o:?}, no scan"), crate::light_chunk_with(t, refs, [None; 9], HEIGHT, true, o)));
        out.push((format!("{o:?}, scans"), crate::light_chunk_with(t, refs, scanned, HEIGHT, true, o)));
    }
    out
}

/// A full layer of leaves at the top of the world, nothing else: the sky above gives 14 in the
/// leaves, then loses one per cell of air below, down to 0.
#[test]
fn leaves_at_the_top_of_the_world_get_the_sky_above() {
    let t = tables();
    let cols = columns(LEAVES);
    for (name, sheets) in lit_every_way(&t, &cols) {
        for y in 0..HEIGHT as usize {
            let want = 14usize.saturating_sub(HEIGHT as usize - 1 - y) as u8;
            for (x, z) in [(0, 0), (8, 8), (15, 15), (0, 15), (7, 3)] {
                assert_eq!(sky_at(&sheets, x, y, z), want, "{name}: cell ({x}, {y}, {z})");
            }
        }
    }
}

/// Open air all the way up keeps the full sky (nothing to light from above), and a stone or a
/// face-closed cell at the top keeps the sky out.
#[test]
fn open_air_stays_full_and_a_closed_top_stays_dark() {
    let t = tables();
    for (name, sheets) in lit_every_way(&t, &columns(0)) {
        assert!(sheets.0.iter().all(Option::is_none), "{name}: air column, every sheet full sky");
    }
    for top in [STONE, PANE] {
        for (name, sheets) in lit_every_way(&t, &columns(top)) {
            for y in [0, 40, HEIGHT as usize - 1] {
                assert_eq!(sky_at(&sheets, 8, y, 8), 0, "{name}: top state {top}, cell y = {y}");
            }
        }
    }
}

/// [`raw_light_at_least`] answers like the resolution for the same world: with the nearby search
/// exactly, without it never against.
#[test]
fn the_cheap_bound_counts_the_sky_above_the_world() {
    let t = tables();
    let cols = columns(LEAVES);
    let refs: Columns = std::array::from_fn(|i| Some(cols[i].as_slice()));
    for y in [95usize, 94, 90, 85, 80] {
        let level = 14usize.saturating_sub(HEIGHT as usize - 1 - y) as u8;
        for (x, z) in [(8usize, 8usize), (0, 15)] {
            for threshold in 1..=15u8 {
                let want = level >= threshold;
                let cell = [x as i32, y as i32, z as i32];
                assert_eq!(
                    raw_light_at_least(&t, refs, HEIGHT, true, cell, threshold, true),
                    Some(want),
                    "cell {cell:?}, threshold {threshold}, search"
                );
                let cheap = raw_light_at_least(&t, refs, HEIGHT, true, cell, threshold, false);
                assert!(cheap.is_none() || cheap == Some(want), "cell {cell:?}, threshold {threshold}, bound only: {cheap:?}");
            }
        }
    }
}
