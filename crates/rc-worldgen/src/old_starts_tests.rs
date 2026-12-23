//! Starts a chunk of an older version can hold.

use super::tests::{dim, world_data};
use super::*;

fn area(s: &Start) -> [i32; 4] {
    [s.bbox.min[0], s.bbox.min[2], s.bbox.max[0], s.bbox.max[2]]
}

/// A start this version draws in an old chunk is only there if the chunk recorded the same one: a
/// village cut by the edge of the explored world has no other half in the new part. Before, every
/// start was drawn again, in the old chunks as elsewhere.
#[test]
fn old_chunks_only_hold_the_starts_they_recorded() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(42));
    let sg = dg.structures.as_ref().expect("structures");
    let around = || (-48..48).flat_map(|x| (-48..48).map(move |z| (x, z)));
    let with_start = |inside_the_band: bool| {
        around().filter_map(|p| Some((p, dg.structure_starts(p.0, p.1).first()?.clone()))).filter(|(_, s)| {
            inside_the_band == (s.bbox.min[1] >= -64 && s.bbox.max[1] < 0)
        }).take(4).collect::<Vec<_>>()
    };
    let (above, below) = (with_start(false), with_start(true));
    assert!(above.len() == 4 && below.len() == 4, "starts near the origin: {} and {}", above.len(), below.len());
    let name = |s: &Start| sg.defs[s.structure].id.clone();
    let held = |(p, s): &((i32, i32), Start), recorded: Vec<(String, [i32; 4])>, band: bool| {
        dg.limit_starts(*p, OldStarts { recorded, band });
        dg.structure_starts(p.0, p.1).iter().any(|now| now.structure == s.structure)
    };
    let clears = sg.starts_clears();
    assert!(!held(&above[0], Vec::new(), false), "nothing recorded");
    assert!(sg.starts_clears() > clears, "references walked before are stale");
    assert!(held(&above[1], vec![(name(&above[1].1), area(&above[1].1))], false), "the same one recorded");
    let elsewhere = area(&above[2].1).map(|v| v + 16);
    assert!(!held(&above[2], vec![(name(&above[2].1), elsewhere)], false), "another one recorded");
    // The part below 0 is made by this version: what holds in it is drawn.
    assert!(!held(&above[3], Vec::new(), true), "a start that leaves the part below 0");
    assert!(held(&below[0], Vec::new(), true), "a start inside the part below 0");
    assert!(!held(&below[1], Vec::new(), false), "the same without a part to make");
    assert!(!held(&below[2], vec![(name(&below[2].1), elsewhere)], true), "its set already has a start here");
    // What was said first stays.
    dg.limit_starts(below[3].0, OldStarts { recorded: Vec::new(), band: true });
    assert!(held(&below[3], Vec::new(), false));
}

/// The starts recorded in a compound: valid ones, with the box of all their pieces.
#[test]
fn recorded_starts_are_read_with_their_area() {
    use rc_proto::nbt::Nbt;
    let compound = |f: Vec<(&str, Nbt)>| Nbt::Compound(f.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
    let piece = |b: [i32; 6]| compound(vec![("BB", Nbt::IntArray(b.to_vec()))]);
    let start = |id: &str, pieces: Vec<Nbt>| {
        compound(vec![("id", Nbt::String(id.into())), ("Children", Nbt::List(pieces))])
    };
    let mine = start("minecraft:mineshaft", vec![piece([0, 10, 0, 5, 20, 5]), piece([-8, 12, 3, 2, 15, 30])]);
    let starts = vec![("minecraft:mineshaft", mine), ("minecraft:fortress", start("INVALID", Vec::new()))];
    let fresh = compound(vec![("starts", compound(starts))]);
    let recorded = crate::structure_nbt::recorded_starts(&fresh);
    assert_eq!(recorded, [("minecraft:mineshaft".to_owned(), [-8, 0, 5, 30])]);
    // A chunk that recorded nothing yet takes what is new as it is.
    let end = Nbt::Byte(0);
    assert_eq!(crate::structure_nbt::added_to_recorded(end, fresh.clone()), fresh);
}
