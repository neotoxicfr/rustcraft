//! Features placed in a hand-filled region: the cases the game's own features do not reach. Game
//! data required (jar 26.3 and rc-data cache); absent: tests skipped.

use std::sync::OnceLock;

use super::*;
use crate::chunkgen::WorldData;
use crate::decor::Decorator;
use crate::decor_blocks::Blocks;
use crate::decor_region::{DecoChunk, Region, Retro};
use crate::structure::tests::world_data;

/// 3×3 chunks around chunk (0, 0), from y = −64 to 319, filled by height.
fn chunks(fill: impl Fn(i32) -> State) -> Vec<DecoChunk> {
    let blocks: Vec<State> = (-64..320).flat_map(|y| std::iter::repeat_n(fill(y), 256)).collect();
    let chunk = |k: i32| DecoChunk::with_blocks(k % 3 - 1, k / 3 - 1, -64, 384, blocks.clone());
    (0..9).map(chunk).collect()
}

fn region<'a>(chunks: &'a mut [DecoChunk], b: &'a Blocks) -> Region<'a> {
    let mut it = chunks.iter_mut();
    Region::new(std::array::from_fn(|_| it.next().expect("nine chunks")), b, 63, 1)
}

/// Runs `f` with a placement context on `chunks`.
fn place<T>(w: &WorldData, chunks: &mut [DecoChunk], f: impl FnOnce(&mut Ctx) -> T) -> T {
    static D: OnceLock<Decorator> = OnceLock::new();
    let d = D.get_or_init(|| Decorator::new(&w.decor, &w.blocks, &["minecraft:plains".into()], 1).expect("decorator"));
    let mut r = region(chunks, &w.blocks);
    f(&mut Ctx::new(&mut r, d))
}

fn state(b: &Blocks, name: &str) -> State {
    b.state_from_str(&format!("minecraft:{name}")).expect("state")
}

fn blocks_named(b: &Blocks, name: &str) -> Pred {
    Pred::Blocks([0; 3], Blockset::parse(&Json::Str(format!("minecraft:{name}")), b).expect("block"))
}

/// A block column takes any number of layers (the ninth used to panic).
#[test]
fn block_column_of_nine_layers() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let names = ["stone", "dirt", "sand", "gravel", "clay", "tuff", "calcite", "andesite", "diorite"];
    let c = BlockColumn {
        layers: names
            .iter()
            .map(|n| BlockColumnLayer { height: IntP::Const(1), provider: Provider::Simple(state(b, n)) })
            .collect(),
        dir: Dir::Up,
        allowed: Pred::True,
        prioritize_tip: false,
    };
    let mut ch = chunks(|_| 0);
    assert!(place(w, &mut ch, |cx| {
        crate::feature_basic::block_column(cx, &c, &mut DecoRng::xoroshiro(1), [5, 70, 9])
    }));
    for (y, n) in (70..).zip(names) {
        assert_eq!(ch[4].blocks[ch[4].index(5, y, 9)], state(b, n), "y = {y}");
    }
}

/// A column that meets an obstacle loses the blocks of its last layers, or of its first ones when
/// its tip has priority.
#[test]
fn block_column_cut_short_by_an_obstacle() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let (stone, dirt, bedrock) = (state(b, "stone"), state(b, "dirt"), state(b, "bedrock"));
    let layer = |height, s| BlockColumnLayer { height: IntP::Const(height), provider: Provider::Simple(s) };
    for (prioritize_tip, left) in [(false, stone), (true, dirt)] {
        let c = BlockColumn {
            layers: vec![layer(2, stone), layer(3, dirt)],
            dir: Dir::Up,
            allowed: blocks_named(b, "air"),
            prioritize_tip,
        };
        let mut ch = chunks(|y| if y == 73 { bedrock } else { 0 });
        assert!(place(w, &mut ch, |cx| {
            crate::feature_basic::block_column(cx, &c, &mut DecoRng::xoroshiro(1), [5, 70, 9])
        }));
        let column: Vec<State> = (70..74).map(|y| ch[4].blocks[ch[4].index(5, y, 9)]).collect();
        assert_eq!(column, [left, left, 0, bedrock], "prioritize_tip = {prioritize_tip}");
    }
}

/// Around a converted chunk, a vein only sees the cells of the band under regeneration: those above
/// are refused before any target test, so they neither count nor draw. The vein then comes out, and
/// leaves its randomness, as where nothing above y = 0 is a target. They used to be counted, and to
/// shift the draws of the feature's next veins.
#[test]
fn vein_ignores_the_cells_outside_the_regenerated_band() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let (stone, dirt, ore) = (state(b, "stone"), state(b, "dirt"), state(b, "diamond_ore"));
    let vein =
        Ore { targets: vec![OreTarget { rule: Rule::Block(b.block(stone)), state: ore }], size: 33, discard: 0.5 };
    let run = |fill: &dyn Fn(i32) -> State, y: i32, seed: i64| {
        let mut ch = chunks(fill);
        for c in &mut ch {
            c.heights = [[320; 256]; 6];
        }
        ch[4].retro = Some(Retro::default());
        let mut rng = DecoRng::xoroshiro(seed);
        let placed = place(w, &mut ch, |cx| crate::feature_basic::ore(cx, &vein, &mut rng, [8, y, 8]));
        let written = |c: &DecoChunk| -> Vec<usize> { (0..c.blocks.len()).filter(|&i| c.blocks[i] == ore).collect() };
        (placed, rng.next_long(), ch.iter().map(written).collect::<Vec<_>>())
    };
    for seed in 0..8 {
        let above = run(&|_| stone, 20, seed);
        assert!(!above.0, "vein above the band, seed {seed}");
        assert_eq!(above, run(&|_| dirt, 20, seed), "vein above the band, seed {seed}");
        let across = run(&|_| stone, 0, seed);
        assert!(across.0, "vein across the top of the band, seed {seed}");
        let below = |y| if y < 0 { stone } else { dirt };
        assert_eq!(across, run(&below, 0, seed), "vein across the top of the band, seed {seed}");
    }
}

/// Quirk of the game: only a cell off the target ends a run of the disk. The block placed under a
/// cell for which the provider gives nothing does not mark what is above that cell.
#[test]
fn disk_run_goes_on_through_a_cell_without_state() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let (stone, gravel, dirt) = (state(b, "stone"), state(b, "gravel"), state(b, "dirt"));
    let c = Disk {
        provider: Provider::RuleBased {
            rules: vec![(blocks_named(b, "stone"), Provider::Simple(dirt))],
            fallback: None,
        },
        target: Pred::True,
        radius: IntP::Const(0),
        half_height: 1,
    };
    let mut ch = chunks(|y| if y == 69 { gravel } else { stone });
    assert!(place(w, &mut ch, |cx| crate::feature_basic::disk(cx, &c, &mut DecoRng::xoroshiro(1), [5, 69, 9])));
    let column: Vec<State> = (67..72).map(|y| ch[4].blocks[ch[4].index(5, y, 9)]).collect();
    assert_eq!(column, [stone, dirt, gravel, dirt, stone]);
    assert_eq!(ch[4].post_process, [[5, 71, 9], [5, 72, 9]]);
}

/// Quirk of the game: the walk around a chest ends at the second opaque neighbour, before a chest
/// in a later direction is seen. Met first, the chest keeps the state as it is.
#[test]
fn chest_reorientation_stops_at_the_second_opaque_neighbour() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let (stone, chest) = (state(b, "stone"), state(b, "chest[facing=north]"));
    let p = [5, 70, 9];
    let turned = |around: [State; 4]| {
        let mut ch = chunks(|_| 0);
        let mut r = region(&mut ch, b);
        for (d, s) in Dir::NESW.into_iter().zip(around) {
            r.set_p(crate::decor_region::add(p, d), s, 2);
        }
        crate::feature_basic::reorient_chest(&r, p, chest)
    };
    assert_eq!(turned([stone, stone, 0, chest]), state(b, "chest[facing=south]"));
    assert_eq!(turned([stone, chest, stone, 0]), chest);
}
