//! Starts of the chunks found on the disk: those they recorded, read back piece by piece. Game data
//! required (jar 26.3 and rc-data cache); absent: tests skipped, except `RUSTCRAFT_OPT_REQUIRE=1`.

use super::tests::{dim, nether, world_data};
use super::*;
use crate::chunkgen::{DimGen, GenSpec, SourceSpec, WorldData};
use crate::jigsaw::Element;
use crate::structure_coded::CodedPiece;
use crate::structure_nbt::{piece_nbt, start_nbt};
use crate::structure_read::recorded_starts;
use rc_proto::nbt::Nbt;

fn end(w: &WorldData, seed: i64) -> DimGen {
    let spec = GenSpec::Noise { settings: "minecraft:end".into(), source: SourceSpec::TheEnd };
    let mut dg = DimGen::new(w, &spec, "minecraft:the_end", seed).unwrap();
    dg.enable_structures(w).unwrap();
    dg
}

/// The `structures` compound of a chunk that recorded `starts`.
fn recorded(dg: &DimGen, starts: &[&Start]) -> Nbt {
    let sg = dg.structures.as_ref().expect("structures");
    let named = starts.iter().map(|s| (sg.defs[s.structure].id.clone(), start_nbt(sg, s))).collect();
    Nbt::Compound(vec![("starts".into(), Nbt::Compound(named))])
}

/// Everything placement reads of a piece, the processors of its templates included.
fn form(dg: &DimGen, p: &Piece) -> String {
    let procs = |e: &Element| match e {
        Element::Single { processors, .. } => {
            format!("{:?}", dg.structures.as_ref().unwrap().procs.get(processors, &dg.blocks))
        }
        _ => String::new(),
    };
    let own = match p {
        Piece::Jigsaw(j) => match &*j.element {
            Element::List { elements, .. } => elements.iter().map(|e| procs(e)).collect(),
            e => procs(e),
        },
        Piece::Coded { id, data, .. } => format!("{id} {data:?}"),
    };
    format!("{:?} {:?} {own}", p.bbox(), piece_nbt(p))
}

fn forms(dg: &DimGen, s: &Start) -> Vec<String> {
    s.pieces.iter().map(|p| form(dg, p)).collect()
}

/// Starts drawn around the origin, four at most, that `keep` accepts.
fn drawn(dg: &DimGen, keep: impl Fn(&Start) -> bool) -> Vec<((i32, i32), Start)> {
    let around = (-64..64).flat_map(|x| (-64..64).map(move |z| (x, z)));
    around
        .filter_map(|p| Some((p, dg.structure_starts(p.0, p.1).first().filter(|s| keep(s))?.clone())))
        .take(4)
        .collect()
}

/// The starts of the seed east of the chunk `from`, one per chunk.
fn above_elsewhere(dg: &DimGen, from: (i32, i32)) -> impl Iterator<Item = ((i32, i32), Start)> + '_ {
    let east = (64..192).flat_map(move |x| (-64..64).map(move |z| (from.0 + x + 64, z)));
    east.filter_map(|p| Some((p, dg.structure_starts(p.0, p.1).first()?.clone())))
}

/// An old chunk holds the starts it recorded and no other: a village cut by the edge of the
/// explored world has no other half in the new part, and the one that was recorded keeps its own
/// pieces. Before, every start was drawn again, then the recorded ones when they were the same.
#[test]
fn old_chunks_hold_the_starts_they_recorded() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(42));
    let sg = dg.structures.as_ref().expect("structures");
    let inside = |b: BBox| b.min[1] >= -64 && b.max[1] < 0;
    let above = drawn(&dg, |s| !inside(s.bbox));
    let below = drawn(&dg, |s| inside(s.ref_box(&sg.defs)));
    assert!(above.len() == 4 && below.len() == 4, "starts near the origin: {} and {}", above.len(), below.len());
    let held = |p: (i32, i32), structures: Option<&Nbt>, drawn: DrawnStarts| {
        dg.limit_starts(p, structures, drawn);
        dg.structure_starts(p.0, p.1).iter().map(|s| s.structure).collect::<Vec<_>>()
    };
    let clears = sg.starts_clears();
    assert!(held(above[0].0, None, DrawnStarts::Nothing).is_empty(), "nothing recorded");
    assert!(sg.starts_clears() > clears, "references walked before are stale");
    // Recorded in the second chunk: what the third one holds, that the seed does not place there.
    let (other, s) = &above[2];
    let clears = sg.starts_clears();
    assert_eq!(held(above[1].0, Some(&recorded(&dg, &[s])), DrawnStarts::Nothing), [s.structure]);
    assert!(sg.starts_clears() > clears);
    let there = &dg.structure_starts(above[1].0.0, above[1].0.1)[0];
    assert_eq!((there.cx, there.cz), above[1].0);
    assert_eq!(forms(&dg, there), forms(&dg, s), "pieces of {other:?}");
    // The part below 0 is made by this version: what holds in it is drawn.
    assert!(held(above[3].0, None, DrawnStarts::BelowZero).is_empty(), "a start that leaves the part below 0");
    let [a, b, c, d] = &below[..] else { unreachable!() };
    assert_eq!(held(a.0, None, DrawnStarts::BelowZero), [a.1.structure], "a start inside the part below 0");
    assert!(held(b.0, None, DrawnStarts::Nothing).is_empty(), "the same without a part to make");
    assert_eq!(held(c.0, Some(&recorded(&dg, &[&c.1])), DrawnStarts::BelowZero), [c.1.structure], "its set already has a start here");
    // What was said first stays.
    dg.limit_starts(d.0, None, DrawnStarts::BelowZero);
    assert_eq!(held(d.0, None, DrawnStarts::Nothing), [d.1.structure]);
    // A chunk not begun, or of an unknown status: all is drawn but the sets it has a start of.
    let mut others = above_elsewhere(&dg, above[3].0);
    let (p, own) = others.next().expect("a start further away");
    let of_another_set = below.iter().chain(&above).map(|(_, s)| s).find(|s| s.structure != own.structure);
    let there = of_another_set.expect("two kinds of structures");
    let both = held(p, Some(&recorded(&dg, &[there])), DrawnStarts::All);
    assert_eq!(both, [there.structure, own.structure], "the recorded start, then that of the seed");
    let (p, own) = others.next().expect("a start further away");
    let one = held(p, Some(&recorded(&dg, &[&own])), DrawnStarts::All);
    assert_eq!(one, [own.structure], "its set already has a start here");
}

/// The part below 0 only takes the starts whose reach holds in it, the 12 blocks a structure that
/// shapes the terrain reaches around itself included. Before, the pieces alone counted.
#[test]
fn the_part_below_0_counts_the_reach_of_a_start() {
    let Some(w) = world_data() else { return };
    let holds = |b: BBox| b.min[1] >= -64 && b.max[1] < 0;
    let near = |seed: i64| {
        let dg = dim(w, Some(seed));
        let sg = dg.structures.clone().expect("structures");
        let found = drawn(&dg, |s| holds(s.bbox) && !holds(s.ref_box(&sg.defs))).into_iter().next();
        found.map(|f| (dg, f.0))
    };
    let (dg, p) = (1..12).find_map(near).expect("a start in the band whose reach leaves it");
    let named = |structures: &Nbt| match structures.get("starts") {
        Some(Nbt::Compound(f)) => f.len(),
        _ => panic!("no starts"),
    };
    assert_eq!((named(&dg.structures_nbt(p.0, p.1)), named(&dg.structures_nbt_retro(p.0, p.1))), (1, 0));
    dg.limit_starts(p, None, DrawnStarts::BelowZero);
    assert!(dg.structure_starts(p.0, p.1).is_empty());
}

/// Every structure of the three dimensions, assembled at three places: its recorded pieces come back
/// as they were, down to the processors of their templates. Only the assembly gives a piece from a
/// pool more height than its template (room kept for its children): read back, it has its own.
#[test]
fn every_structure_comes_back_from_its_record() {
    let Some(w) = world_data() else { return };
    let mut kinds = std::collections::BTreeSet::new();
    for dg in [dim(w, Some(7)), nether(w, 7), end(w, 7)] {
        let sg = dg.structures.as_ref().expect("structures");
        let t = dg.structure_terrain().expect("terrain");
        for def in &sg.defs {
            for (cx, cz) in [(10, 10), (-33, 60), (150, -90)] {
                let Some(mut s) = sg.start_anywhere(&def.id, cx, cz, t, &dg.blocks) else { continue };
                let again = recorded_starts(sg, &dg.blocks, (cx, cz), &recorded(&dg, &[&s]));
                assert_eq!(again.len(), 1, "{}", def.id);
                assert_eq!((again[0].structure, again[0].cx, again[0].cz), (s.structure, cx, cz), "{}", def.id);
                assert!(again[0].unread.is_empty(), "{}: {:?}", def.id, again[0].unread);
                for p in &mut s.pieces {
                    if let Piece::Jigsaw(j) = p {
                        j.bbox = j.element.bbox(&sg.templates, &dg.blocks, j.pos, j.rot);
                    }
                }
                let mut whole = s.pieces[0].bbox();
                s.pieces.iter().for_each(|p| whole.encapsulate(&p.bbox()));
                assert_eq!(again[0].bbox, whole, "{}", def.id);
                for (now, before) in forms(&dg, &again[0]).iter().zip(forms(&dg, &s)) {
                    let same = now.bytes().zip(before.bytes()).take_while(|(a, b)| a == b).count();
                    assert!(*now == before, "{}: {:.200} instead of {:.200}", def.id, &now[same..], &before[same..]);
                }
                kinds.extend(s.pieces.iter().map(|p| match p {
                    Piece::Jigsaw(_) => "jigsaw",
                    Piece::Coded { id, .. } => *id,
                }));
            }
        }
    }
    let expected = [
        "buried_treasure",
        "desert_pyramid",
        "end_city",
        "igloo",
        "jigsaw",
        "jungle_temple",
        "mansion",
        "mineshaft_corridor",
        "mineshaft_crossing",
        "mineshaft_room",
        "mineshaft_stairs",
        "monument",
        "nether_fortress",
        "nether_fossil",
        "ocean_ruin",
        "ruined_portal",
        "shipwreck",
        "stronghold",
        "swamp_hut",
    ];
    assert_eq!(kinds.into_iter().collect::<Vec<_>>(), expected);
}

/// A start recorded in a chunk where the seed places nothing reaches the chunks it crosses, also
/// those whose references were walked before it was known. Before, the walk passed over that chunk.
#[test]
fn a_recorded_start_is_referenced_where_the_seed_places_none() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(42));
    let sg = dg.structures.as_ref().expect("structures");
    let t = dg.structure_terrain().expect("terrain");
    let empty = |&(x, z): &(i32, i32)| !sg.any_structure_chunk(x, z, t);
    let p = (0..400).map(|i| (100 + i % 20, 100 + i / 20)).find(empty).expect("a chunk without candidate");
    let village = sg.start_anywhere("minecraft:village_plains", p.0, p.1, t, &dg.blocks).expect("village");
    let piece = village.pieces.last().expect("pieces").bbox();
    let crossed = (piece.min[0] >> 4, piece.min[2] >> 4);
    let references = |paths: ReferencePaths| {
        let of = sg.references_with(crossed.0, crossed.1, t, &dg.blocks, paths);
        of.get(&village.structure).is_some_and(|lists| lists.iter().any(|l| (l[0].cx, l[0].cz) == p))
    };
    assert!(!references(ReferencePaths::NEW));
    let clears = sg.starts_clears();
    dg.limit_starts(p, Some(&recorded(&dg, &[&village])), DrawnStarts::Nothing);
    assert!(sg.starts_clears() > clears, "references walked before are stale");
    for paths in [ReferencePaths::UNFILTERED, ReferencePaths::PER_CHUNK, ReferencePaths::NEW] {
        assert!(references(paths), "{paths:?}");
    }
}

/// A piece that cannot be read is left out alone, a structure this version does not have with its
/// whole start; what placement changes in the others is written back at their own place.
#[test]
fn an_unreadable_piece_leaves_the_others_in_their_place() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(42));
    let sg = dg.structures.as_ref().expect("structures");
    let t = dg.structure_terrain().expect("terrain");
    let p = (10, 10);
    let mine = sg.start_anywhere("minecraft:mineshaft", p.0, p.1, t, &dg.blocks).expect("mineshaft");
    let mut structures = recorded(&dg, &[&mine]);
    fn field<'a>(n: &'a mut Nbt, key: &str) -> &'a mut Nbt {
        let Nbt::Compound(f) = n else { panic!("{key}: no compound") };
        &mut f.iter_mut().find(|(k, _)| k == key).unwrap_or_else(|| panic!("{key} missing")).1
    }
    let Nbt::Compound(starts) = field(&mut structures, "starts") else { unreachable!() };
    starts.push(("other:castle".into(), starts[0].1.clone()));
    starts.push(("minecraft:fortress".into(), Nbt::Compound(vec![("id".into(), Nbt::String("INVALID".into()))])));
    let Nbt::List(children) = field(&mut starts[0].1, "Children") else { unreachable!() };
    let corridor = |n: &Nbt| n.get("id").and_then(Nbt::as_str) == Some("minecraft:mscorridor");
    let place = children.iter().rposition(corridor).expect("a corridor");
    assert!(place > 1);
    *field(&mut children[0], "id") = Nbt::String("other:hall".into());
    field(&mut children[1], "BB").clone_from(&Nbt::IntArray(vec![0; 5]));
    let before = children.clone();

    let read = recorded_starts(sg, &dg.blocks, p, &structures);
    assert_eq!((read.len(), read[0].pieces.len(), &read[0].unread[..]), (1, mine.pieces.len() - 2, &[0, 1][..]));
    let same =
        read[0].pieces.iter().enumerate().all(|(i, piece)| piece_nbt(piece) == before[read[0].recorded_place(i)]);
    assert!(same, "every piece knows its place");

    dg.limit_starts(p, Some(&structures), DrawnStarts::Nothing);
    let live = dg.structure_starts(p.0, p.1);
    let Piece::Coded { data, .. } = &live[0].pieces[place - 2] else { panic!("corridor") };
    let CodedPiece::MsCorridor { spider_placed, .. } = &**data else { panic!("corridor") };
    spider_placed.store(true, Ordering::Relaxed);
    let placed = dg.placed_pieces(p.0, p.1);
    assert!(crate::structure_nbt::write_placed_pieces(&mut structures, &placed));
    let Nbt::List(children) = field(field(field(&mut structures, "starts"), "minecraft:mineshaft"), "Children") else {
        unreachable!()
    };
    *field(&mut children[place], "hps") = Nbt::Byte(0);
    assert_eq!(*children, before, "only the flag of the corridor changed");
}

/// A chunk that recorded nothing yet takes what is new as it is.
#[test]
fn a_chunk_without_record_takes_the_new_starts() {
    let fresh = Nbt::Compound(vec![("starts".into(), Nbt::Compound(Vec::new()))]);
    assert_eq!(crate::structure_nbt::added_to_recorded(Nbt::Byte(0), fresh.clone()), fresh);
}
