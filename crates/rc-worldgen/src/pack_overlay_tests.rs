//! Data packs over the generation data, generator settings written in place, noises out of range,
//! and the states a mirror leaves alone. Game data absent: tests skipped, except
//! `RUSTCRAFT_OPT_REQUIRE=1` (see `structure_tests`).

use std::sync::Arc;

use crate::PackOverlay;
use crate::chunkgen::{DimGen, GenSpec, SourceSpec, WorldData};
use crate::decor_region::DecoChunk;
use crate::json::{self, Json};
use crate::structure::tests::world_data;
use crate::template::{Mirror, Rot};
use crate::terrain::BiomeCache;

const OVERWORLD: &str = "minecraft:overworld";
const SETTINGS: &str = "data/minecraft/worldgen/noise_settings/overworld.json";

/// The game's generation data under `packs`.
fn under(packs: PackOverlay) -> Arc<WorldData> {
    let v = rc_data::load_cached(rc_data::game::VERSION).expect("game data");
    let jar = rc_data::locate(rc_data::game::VERSION).expect("game installation").client_jar;
    let reports = rc_data::cache_root().join(rc_data::game::VERSION).join("generated").join("reports");
    WorldData::shared(&jar, Some(&reports), &v, &Arc::new(packs)).expect("generation data")
}

fn terrain(w: &WorldData, spec: &GenSpec) -> DecoChunk {
    let dg = DimGen::new(w, spec, OVERWORLD, 1).expect("generator");
    let mut biomes = BiomeCache::default();
    dg.prepare_biomes(&mut biomes, &[(0, 0)]);
    dg.terrain(0, 0, &biomes, None)
}

fn noise(settings: &str, source: SourceSpec) -> GenSpec {
    GenSpec::Noise { settings: settings.into(), source }
}

/// A pack that turns the default block of the overworld's noise settings into sandstone: the deep
/// ground is made of it, and the game's own data stay what they were.
#[test]
fn a_pack_changes_the_ground() {
    let Some(w) = world_data() else { return };
    let own = w.pack.raw("noise_settings", OVERWORLD).expect("noise settings");
    assert!(own.contains("minecraft:stone"), "default block of the overworld");
    let changed = own.replacen("minecraft:stone", "minecraft:sandstone", 1);
    let j = json::parse(&changed).unwrap();
    let default_block = j.get("default_block").and_then(|b| b.get("Name").or(Some(b))).and_then(Json::as_str);
    assert_eq!(default_block, Some("minecraft:sandstone"), "the first stone of the file is the default block");
    let packs = PackOverlay { files: [(SETTINGS.to_owned(), Arc::from(changed.into_bytes()))].into(), ..Default::default() };
    let packed = under(packs.clone());
    assert!(Arc::ptr_eq(&packed, &under(packs)), "same packs: same data");

    let spec = noise(OVERWORLD, SourceSpec::MultiNoise(OVERWORLD.into()));
    let count = |w: &WorldData, name: &str| {
        let s = w.blocks.state_from_str(name).unwrap();
        terrain(w, &spec).blocks.iter().filter(|&&b| b == s).count()
    };
    // The surface rules name some stone themselves: that one stays.
    let (stone, before) = (count(&packed, "minecraft:stone"), count(w, "minecraft:stone"));
    assert!(before > 5_000 && stone < 100, "{stone} blocks of stone left, {before} without the pack");
    assert_eq!(count(&packed, "minecraft:sandstone"), before - stone + count(w, "minecraft:sandstone"));
}

/// A pack's `filter` hides the game's files its patterns name, on both readers; a file the packs
/// leave on the stack comes back; templates are read too.
#[test]
fn a_filter_hides_the_games_files() {
    let Some(w) = world_data() else { return };
    let meta = r#"{"filter":{"block":[{"path":"worldgen/(noise|structure_set)/.*"},{"path":"structure/igloo/.*"}]}}"#;
    let filter = rc_data::pack_filter::filter(&meta.parse().expect("JSON")).expect("filter");
    let set = |id: &str| format!("data/minecraft/worldgen/structure_set/{id}.json");
    let packs = PackOverlay {
        filters: vec![filter],
        files: [
            (set("igloos"), Arc::from(&br#"{"back":true}"#[..])),
            ("data/t/structure/house.nbt".to_owned(), Arc::from(&b"nbt"[..])),
        ]
        .into(),
    };
    let mut pack = crate::data::DataPack::clone(&w.pack);
    let mut decor = w.decor.clone();
    pack.apply(&packs).unwrap();
    decor.apply(&packs);
    assert!(!w.pack.ids("noise").is_empty() && pack.ids("noise").is_empty(), "noises hidden");
    assert_eq!(pack.ids("structure_set"), ["minecraft:igloos"]);
    assert_eq!(decor.ids("structure_set"), ["minecraft:igloos"]);
    assert_eq!(pack.ids("biome"), w.pack.ids("biome"), "the other folders stay");
    assert_eq!(pack.ids("biome_parameters"), w.pack.ids("biome_parameters"), "a report is no pack file");
    let templates = decor.files_of("template");
    assert!(templates.contains_key("t:house"));
    assert!(!templates.keys().any(|k| k.starts_with("minecraft:igloo/")), "templates hidden");
    assert!(templates.contains_key("minecraft:shipwreck/with_mast"));
}

/// `/reload` brings the templates and the block tags of the packs, nothing else.
#[test]
fn a_reload_brings_templates_and_block_tags_alone() {
    let overlay = |entries: &[(&str, &str)]| PackOverlay {
        files: entries.iter().map(|(k, v)| ((*k).to_owned(), Arc::from(v.as_bytes()))).collect(),
        ..Default::default()
    };
    let opened = overlay(&[
        ("data/t/worldgen/biome/a.json", "old"),
        ("data/t/structure/a.nbt", "old"),
        ("data/t/structure/gone.nbt", "old"),
        ("data/minecraft/tags/block/dirt.json", "old"),
    ]);
    let reread = overlay(&[
        ("data/t/worldgen/biome/a.json", "new"),
        ("data/t/worldgen/biome/b.json", "new"),
        ("data/t/structure/a.nbt", "new"),
        ("data/minecraft/tags/block/dirt.json", "new"),
    ]);
    let expected = overlay(&[
        ("data/t/worldgen/biome/a.json", "old"),
        ("data/t/structure/a.nbt", "new"),
        ("data/minecraft/tags/block/dirt.json", "new"),
    ]);
    assert_eq!(opened.reloaded_with(&reread), expected);
}

/// Noise settings and a climate list written in the world's file instead of being named: the same
/// ground as with their names, and a single-biome list gives that biome.
#[test]
fn settings_written_in_place_make_the_same_ground() {
    let Some(w) = world_data() else { return };
    let named = noise(OVERWORLD, SourceSpec::Fixed("minecraft:desert".into()));
    let own = w.pack.raw("noise_settings", OVERWORLD).expect("noise settings").trim_start().to_owned();
    let list = r#"{"type":"minecraft:multi_noise","biomes":[{"biome":"desert","parameters":{"temperature":0,
        "humidity":[-1.0,1.0],"continentalness":0.0,"erosion":0.0,"weirdness":0.0,"depth":0.0,"offset":0.0}}]}"#;
    let written = noise(&own, SourceSpec::MultiNoiseList(json::parse(list).unwrap()));
    let (a, b) = (terrain(w, &named), terrain(w, &written));
    assert!(a.blocks == b.blocks, "another ground");
    assert!(a.biomes == b.biomes, "another biome");
}

/// Mirrored states like the game's: a chest turns round but keeps its half, an anvil keeps its
/// facing, fire and chorus plants keep their sides (rotated too).
#[test]
fn a_mirror_leaves_chest_halves_anvils_and_fire() {
    let Some(w) = world_data() else { return };
    let through = |text: &str, m: Mirror, r: Rot| {
        let s = w.blocks.state_from_str(text).unwrap_or_else(|| panic!("{text}"));
        w.blocks.describe(w.templates.transforms.apply(s, m, r))
    };
    let full = |text: &str| w.blocks.describe(w.blocks.state_from_str(text).unwrap());
    let (lr, fb) = (Mirror::LeftRight, Mirror::FrontBack);
    for (from, m, r, to) in [
        ("minecraft:chest[facing=north,type=left]", lr, Rot::None, "minecraft:chest[facing=south,type=left]"),
        ("minecraft:chest[facing=east,type=right]", fb, Rot::None, "minecraft:chest[facing=west,type=right]"),
        ("minecraft:chest[facing=east,type=right]", lr, Rot::None, "minecraft:chest[facing=east,type=right]"),
        ("minecraft:anvil[facing=north]", lr, Rot::None, "minecraft:anvil[facing=north]"),
        ("minecraft:damaged_anvil[facing=east]", fb, Rot::None, "minecraft:damaged_anvil[facing=east]"),
        ("minecraft:anvil[facing=north]", Mirror::None, Rot::Cw90, "minecraft:anvil[facing=east]"),
        ("minecraft:fire[north=true]", lr, Rot::None, "minecraft:fire[north=true]"),
        ("minecraft:fire[north=true]", Mirror::None, Rot::Cw90, "minecraft:fire[north=true]"),
        ("minecraft:chorus_plant[north=true,up=true]", lr, Rot::Cw180, "minecraft:chorus_plant[north=true,up=true]"),
        // The rules that do exist.
        ("minecraft:oak_fence[north=true]", lr, Rot::None, "minecraft:oak_fence[south=true]"),
        ("minecraft:oak_door[hinge=left,facing=east]", lr, Rot::None, "minecraft:oak_door[hinge=right,facing=east]"),
    ] {
        assert_eq!(through(from, m, r), full(to), "{from} through {m:?} {r:?}");
    }
}

/// A noise whose amplitudes leave the format's bounds is refused, the bounds themselves are not.
#[test]
fn noise_amplitudes_out_of_bounds_are_refused() {
    let read = |fields: &str| {
        let j = json::parse(&format!(r#"{{"base_octave": -3, {fields}}}"#)).unwrap();
        crate::noise::NormalNoise::from_json(&j).is_ok()
    };
    for amplitude in ["1e6", "1.0", "0.0000100001"] {
        assert!(read(&format!(r#""base_amplitude": {amplitude}"#)), "{amplitude} refused");
    }
    for amplitude in ["0", "-1", "1.1e6", "0.000009"] {
        assert!(!read(&format!(r#""base_amplitude": {amplitude}"#)), "{amplitude} accepted");
    }
    // `normalize` in a pack's file: a number is no boolean there (a world's file has its bytes turned
    // back into booleans before, `file_json`).
    for (normalize, valid) in [("true", true), ("0", false), ("1", false), (r#""legacy""#, true), ("2", false)] {
        assert_eq!(read(&format!(r#""normalize": {normalize}"#)), valid, "{normalize}");
    }
    for (modifiers, valid) in [("[0]", true), ("[1000000]", true), ("[-0.1]", false), ("[1000001]", false)] {
        assert_eq!(read(&format!(r#""amplitude_modifiers": {modifiers}"#)), valid, "{modifiers}");
    }
}
