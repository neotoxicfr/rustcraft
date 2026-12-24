//! Coordinates suggested for the point the player aims at.

use crate::parse::{Source, completions, parse};
use crate::suggest::Suggestions;
use crate::suggest_equivalence_tests::real_trees;

/// The point aimed at is suggested rounded half up on the number as written. Before: on its binary
/// value, half to even (64.12 on top of a snow layer).
#[test]
fn the_point_aimed_at_is_rounded_like_the_game() {
    let (trees, mut data) = real_trees();
    data.op_level = 2;
    data.target_block = None;
    data.target_point = Some([1.005, 64.125, -2.5]);
    let input: Vec<char> = "tp ".chars().collect();
    let src = Source { restricted: true, selectors: true };
    let parsed = parse(&trees[2], &input, &data, src);
    let offered = Suggestions::merge(&input, completions(&trees[2], &parsed, &input, input.len(), &data, src).local);
    let shown = format!("{offered:?}");
    assert!(shown.contains("\"1.01 64.13 -2.50\""), "{shown}");
}
