//! Structure starts against the values of the game (`structures_<dimension>_<seed>.nbt`): the rings
//! of the strongholds, then what each chunk around the origin starts, piece by piece, as it is saved.

mod common;

use rayon::prelude::*;
use rc_proto::Reader;
use rc_proto::nbt::Nbt;
use rc_worldgen::chunkgen::{DimGen, GenSpec, SourceSpec, WorldData};
use rc_worldgen::structure::Placement;

/// First difference between two trees, the order of the fields ignored.
fn difference(path: &str, ours: &Nbt, game: &Nbt) -> Option<String> {
    match (ours, game) {
        (Nbt::Compound(a), Nbt::Compound(b)) => {
            let extra = a.iter().find(|(k, _)| game.get(k).is_none()).map(|(k, v)| format!("{path}/{k}: extra {v:?}"));
            extra.or_else(|| {
                b.iter().find_map(|(k, v)| match ours.get(k) {
                    Some(o) => difference(&format!("{path}/{k}"), o, v),
                    None => Some(format!("{path}/{k}: missing {v:?}")),
                })
            })
        }
        (Nbt::List(a), Nbt::List(b)) if a.len() == b.len() => {
            a.iter().zip(b).enumerate().find_map(|(i, (a, b))| difference(&format!("{path}[{i}]"), a, b))
        }
        (Nbt::List(a), Nbt::List(b)) => Some(format!("{path}: {} elements, game {}", a.len(), b.len())),
        _ => (ours != game).then(|| format!("{path}: {ours:?}, game {game:?}")),
    }
}

/// Number of starts compared.
fn check(w: &WorldData, dimension: &str, seed: i64, radius: i32) -> usize {
    let Some(dir) = common::ref_dir() else { return 0 };
    let bin = std::fs::read(dir.join(format!("structures_{dimension}_{seed}.nbt"))).expect("structures");
    let (_, game) = rc_proto::nbt::read_named(&mut Reader::new(&bin)).expect("tags").expect("root");
    let source = if dimension == "end" { SourceSpec::TheEnd } else { SourceSpec::MultiNoise(dimension.into()) };
    let spec = GenSpec::Noise { settings: format!("minecraft:{dimension}"), source };
    let full = if dimension == "overworld" { "overworld".to_owned() } else { format!("the_{dimension}") };
    let mut dg = DimGen::new(w, &spec, &format!("minecraft:{full}"), seed).expect("generator");
    dg.enable_structures(w).expect("structures");
    let (sg, t) = (dg.structures.clone().expect("structures"), dg.structure_terrain().expect("terrain"));
    let mut bad = Vec::new();
    let mut chunks: Vec<(i32, i32)> = (-radius..radius).flat_map(|x| (-radius..radius).map(move |z| (x, z))).collect();
    if let Some(Nbt::IntArray(rings)) = game.get("rings") {
        let set = sg.sets.iter().position(|s| matches!(s.placement, Placement::Rings { .. })).expect("rings");
        let ours: Vec<i32> = sg.ring_positions(set, t).iter().flat_map(|&(x, z)| [x, z]).collect();
        if &ours != rings {
            let at = ours.iter().zip(rings).position(|(a, b)| a != b);
            bad.push(format!("rings: {} values, game {}, first difference {at:?}", ours.len(), rings.len()));
        }
        chunks.extend(rings.as_chunks::<2>().0[..3].iter().map(|c| (c[0], c[1])));
    }
    let Some(Nbt::List(listed)) = game.get("chunks") else { panic!("chunks") };
    let mut compared = 0;
    let of_game: std::collections::BTreeMap<(i32, i32), Nbt> = listed
        .iter()
        .map(|c| {
            let Nbt::Compound(fields) = c else { panic!("chunk") };
            let Some(Nbt::IntArray(at)) = c.get("at") else { panic!("position") };
            let starts: Vec<_> = fields.iter().filter(|(k, _)| k != "at").cloned().collect();
            compared += starts.len();
            ((at[0], at[1]), Nbt::Compound(starts))
        })
        .collect();
    let none = Nbt::Compound(Vec::new());
    bad.par_extend(chunks.par_iter().filter_map(|&(x, z)| {
        difference(&format!("({x}, {z})"), &dg.starts_nbt(x, z), of_game.get(&(x, z)).unwrap_or(&none))
    }));
    for b in bad.iter().take(20) {
        eprintln!("{dimension} {seed}: {}", b.chars().take(400).collect::<String>());
    }
    assert!(bad.is_empty(), "{dimension} {seed}: {} chunks of {} differ", bad.len(), chunks.len());
    compared
}

#[test]
fn structure_starts_match_game() {
    if common::ref_dir().is_none() {
        return;
    }
    let jar = common::client_jar().expect("installed game");
    let v = rc_data::load_or_prepare(rc_data::game::VERSION, |m| eprintln!("rc-data : {m}")).expect("rc-data");
    let reports = rc_data::cache_root().join(rc_data::game::VERSION).join("generated").join("reports");
    let w = WorldData::load(&jar, Some(&reports), &v).expect("data");
    let seeds = [0, -6214586474519478921, 1234567890123456789];
    let overworld: usize = seeds.iter().map(|&s| check(&w, "overworld", s, 64)).sum();
    let nether: usize = [seeds[0], seeds[2]].iter().map(|&s| check(&w, "nether", s, 48)).sum();
    let end = check(&w, "end", 0, 96);
    // All the starts the game gives there (the probe is fixed: same seeds, same radii).
    assert_eq!((overworld, nether, end), (382, 467, 3), "starts of the reference");
}
