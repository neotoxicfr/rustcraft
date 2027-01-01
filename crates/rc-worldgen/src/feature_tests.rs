//! Features loaded from hand-written data and placed in a hand-filled region: what the game
//! refuses at loading, and the cases its own features do not reach. Game data required (jar 26.3
//! and rc-data cache); absent: tests skipped.

use std::sync::OnceLock;

use super::*;
use crate::chunkgen::WorldData;
use crate::decor::Decorator;
use crate::decor_blocks::Blocks;
use crate::decor_data::DecorData;
use crate::decor_region::{DecoChunk, Region, Retro};
use crate::structure::tests::world_data;
use rc_proto::nbt::Nbt;

/// Loads the feature written in `json` with `reg`, its references read from `data`.
fn load_in(reg: &mut Registry, b: &Blocks, data: &DecorData, json: &str) -> Result<Feature, Error> {
    let biome_index = Default::default();
    let mut c = ParseCtx { b, data, biome_index: &biome_index, providers: Default::default(), resolving: Vec::new() };
    let id = reg.feature_ref(&crate::json::parse(json).expect("json"), &mut c)?;
    Ok(reg.features[id.0 as usize].clone())
}

fn load(w: &WorldData, json: &str) -> Result<Feature, Error> {
    load_in(&mut Registry::default(), &w.blocks, &w.decor, json)
}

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

/// A cycle of references, through both registries, is an error naming it (it used to recurse until
/// the stack overflowed), and leaves nothing behind: the same reference fails the same way again.
#[test]
fn reference_cycles_are_errors() {
    let Some(w) = world_data() else { return };
    let mut data = w.decor.clone();
    data.insert(
        "feature/minecraft:loop_a",
        r#"{"type": "minecraft:sequence", "features": ["minecraft:loop_b"]}"#.into(),
    );
    data.insert("placed_feature/minecraft:loop_b", r#"{"feature": "minecraft:loop_a", "placement": []}"#.into());
    let mut reg = Registry::default();
    for _ in 0..2 {
        let e = load_in(&mut reg, &w.blocks, &data, r#""minecraft:loop_a""#).expect_err("cycle").to_string();
        let cycle = "feature/minecraft:loop_a -> placed_feature/minecraft:loop_b -> feature/minecraft:loop_a";
        assert!(e.contains(cycle), "{e}");
    }
    // Twice the same reference, one after the other, is no cycle.
    let twice =
        r#"{"type": "minecraft:sequence", "features": ["minecraft:lake_lava_surface", "minecraft:lake_lava_surface"]}"#;
    load_in(&mut reg, &w.blocks, &data, twice).expect("no cycle");
}

/// An inline placed feature has both `feature` and `placement`: a bare configured feature is not
/// one, whether it has a `feature` field of its own (taken for a placed feature's, it was looked up
/// in the wrong registry) or not.
#[test]
fn inline_placed_feature_needs_its_placement() {
    let Some(w) = world_data() else { return };
    let nested = |inner: &str| load(w, &format!(r#"{{"type": "minecraft:coral_tree", "feature": {inner}}}"#));
    nested(r#"{"feature": {"type": "minecraft:no_op"}, "placement": []}"#).expect("placed feature");
    for bare in [
        r#"{"type": "minecraft:no_op"}"#,
        r#"{"type": "minecraft:coral_claw", "feature": "minecraft:lake_lava_surface"}"#,
        r#"{"feature": {"type": "minecraft:no_op"}}"#,
    ] {
        assert!(nested(bare).is_err(), "{bare}");
    }
}

/// The lists of placed features are never empty: a random choice in an empty one used to panic at
/// its first placement.
#[test]
fn empty_feature_lists_are_refused() {
    let Some(w) = world_data() else { return };
    for t in ["simple_random_selector", "sequence", "overlay"] {
        let with = |list: &str| load(w, &format!(r#"{{"type": "minecraft:{t}", "features": {list}}}"#));
        with(r#"["minecraft:lake_lava_surface"]"#).expect(t);
        assert!(with("[]").is_err(), "{t}");
    }
}

/// `replaceable_blocks` is a set of blocks (name, tag or list). A predicate used to load, then to
/// match no block at all.
#[test]
fn replaceable_blocks_is_a_block_set() {
    let Some(w) = world_data() else { return };
    let with = |set: &str| {
        load(
            w,
            &format!(
                r#"{{"type": "minecraft:speleothem", "base_block": {{"id": "minecraft:dripstone_block"}},
                    "pointed_block": {{"id": "minecraft:pointed_dripstone"}}, "replaceable_blocks": {set}}}"#
            ),
        )
    };
    let stone = w.blocks.block_id("stone").expect("stone");
    for set in [r#""minecraft:stone""#, r#"["minecraft:stone"]"#, r##""#minecraft:base_stone_overworld""##] {
        let Feature::Speleothem(s) = with(set).expect(set) else { panic!("not a speleothem") };
        assert!(s.replaceable.contains(stone), "{set}");
    }
    let predicate = r#"{"type": "minecraft:matching_block_tag", "tag": "minecraft:base_stone_overworld"}"#;
    assert!(with(predicate).is_err());
}

/// The radius of a large speleothem goes from 1 to 16: past 16, the shift allowed to the wind was
/// negative and the first anchoring panicked.
#[test]
fn large_speleothem_radius_is_bounded() {
    let Some(w) = world_data() else { return };
    let with = |radius: &str| {
        load(
            w,
            &format!(
                r#"{{"type": "minecraft:large_speleothem", "base_block": "minecraft:dripstone_block", "replaceable_blocks": "minecraft:stone",
                    "column_radius": {radius}, "height_scale": 1.0, "max_column_radius_to_cave_height_ratio": 0.5,
                    "stalactite_bluntness": 1.0, "stalagmite_bluntness": 1.0, "wind_speed": 0.5,
                    "min_radius_for_wind": 1, "min_bluntness_for_wind": 0.0}}"#
            ),
        )
    };
    for radius in ["1", "16", r#"{"type": "minecraft:uniform", "min_inclusive": 3, "max_inclusive": 16}"#] {
        with(radius).expect(radius);
    }
    for radius in ["0", "17", r#"{"type": "minecraft:uniform", "min_inclusive": 3, "max_inclusive": 19}"#] {
        assert!(with(radius).is_err(), "{radius}");
    }
}

/// The crystal of a pillar takes the invulnerability and the beam target of its feature, and by
/// default neither.
#[test]
fn end_crystal_takes_the_settings_of_its_feature() {
    let Some(w) = world_data() else { return };
    let crystal = |settings: &str| {
        let f = load(
            w,
            &format!(
                r#"{{"type": "minecraft:end_spike",
                    "spikes": [{{"centerX": 8, "centerZ": 8, "radius": 1, "height": 70}}]{settings}}}"#
            ),
        );
        let Feature::EndSpike(c) = f.expect(settings) else { panic!("not a pillar feature") };
        let mut ch = chunks(|_| 0);
        place(w, &mut ch, |cx| crate::feature_end::end_spike(cx, &c, &mut DecoRng::xoroshiro(1), [0, 0, 0]));
        assert_eq!(ch[4].entities.len(), 1);
        ch[4].entities.remove(0)
    };
    let e = crystal(r#", "crystal_invulnerable": true, "crystal_beam_target": [0, 128, 0]"#);
    assert_eq!(e.get("Invulnerable"), Some(&Nbt::Byte(1)));
    assert_eq!(e.get("beam_target"), Some(&Nbt::IntArray(vec![0, 128, 0])));
    let e = crystal("");
    assert_eq!(e.get("Invulnerable"), Some(&Nbt::Byte(0)));
    assert_eq!(e.get("beam_target"), None);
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

/// Loads the feature `fields` as a command writes it: numbers with their tag type.
fn load_command(w: &WorldData, fields: &[(&str, Nbt)]) -> Result<Feature, Error> {
    let value = Nbt::Compound(fields.iter().map(|(k, v)| ((*k).into(), v.clone())).collect());
    let json = crate::json::from_command(&value).expect("value of a command");
    crate::decor::check_feature(&w.decor, &w.blocks, &json)?;
    let (mut reg, biome_index) = (Registry::default(), Default::default());
    let (b, data) = (&w.blocks, &w.decor);
    let mut c = ParseCtx { b, data, biome_index: &biome_index, providers: Default::default(), resolving: Vec::new() };
    let id = reg.feature_ref(&json, &mut c)?;
    Ok(reg.features[id.0 as usize].clone())
}

/// Written in a command, any number does for a boolean and a byte for an integer. In a file of a
/// pack only `true` and `false` are booleans. Before: `1b` was turned into `true`, then the field
/// was silently left at its default.
#[test]
fn numbers_of_a_command_are_booleans_and_integers() {
    let Some(w) = world_data() else { return };
    let text = |s: &str| Nbt::String(s.into());
    let values = [
        (Nbt::Int(1), true),
        (Nbt::Byte(1), true),
        (Nbt::Double(1.5), true),
        (Nbt::Double(0.5), true),
        (Nbt::Int(256), true),
        (Nbt::Long(1 << 32), true),
        (Nbt::Byte(0), false),
        (Nbt::Double(0.0), false),
    ];
    for (value, expected) in values {
        let read = load_command(w, &[("type", text("minecraft:end_podium")), ("active", value.clone())]);
        assert!(matches!(read, Ok(Feature::EndPodium { active }) if active == expected), "{value:?}: {read:?}");
    }
    let growth = [
        ("type", text("minecraft:multiface_growth")),
        ("block", text("minecraft:glow_lichen")),
        ("search_range", Nbt::Byte(1)),
        ("can_place_on_floor", Nbt::Int(1)),
        ("can_be_placed_on", text("minecraft:stone")),
    ];
    let Feature::Multiface(m) = load_command(w, &growth).expect("growth") else { panic!("not a growth") };
    assert!(m.search_range == 1 && m.floor && !m.ceiling);
    // Present, a value of another kind is an error, never the default.
    let wrong = [("type", text("minecraft:end_podium")), ("active", text("yes"))];
    assert!(load_command(w, &wrong).is_err());
    assert!(load(w, r#"{"type": "minecraft:end_podium", "active": 1}"#).is_err(), "in a file");
}

/// The three providers with a noise, written in a command: the seed is a number of any type.
/// Before: `dual_noise` refused every one of them for its seed.
#[test]
fn noise_providers_of_a_command_read_their_seed() {
    let Some(w) = world_data() else { return };
    let text = |s: &str| Nbt::String(s.into());
    let compound = |f: &[(&str, Nbt)]| Nbt::Compound(f.iter().map(|(k, v)| ((*k).into(), v.clone())).collect());
    let stone = || Nbt::List(vec![compound(&[("id", text("minecraft:stone"))])]);
    let noise = || compound(&[("base_octave", Nbt::Int(0)), ("base_amplitude", Nbt::Double(1.0))]);
    let kinds = [
        ("minecraft:noise", vec![("states", stone())]),
        (
            "minecraft:noise_threshold",
            vec![
                ("threshold", Nbt::Double(0.0)),
                ("high_chance", Nbt::Double(0.5)),
                ("default_state", compound(&[("id", text("minecraft:stone"))])),
                ("low_states", stone()),
                ("high_states", stone()),
            ],
        ),
        (
            "minecraft:dual_noise",
            vec![
                ("states", stone()),
                ("variety", Nbt::IntArray(vec![1, 3])),
                ("slow_noise", noise()),
                ("slow_scale", Nbt::Double(1.0)),
            ],
        ),
    ];
    for (kind, own) in kinds {
        for seed in [Nbt::Int(2345), Nbt::Long(2345), Nbt::Long(1 << 40)] {
            let mut fields =
                vec![("type", text(kind)), ("seed", seed.clone()), ("noise", noise()), ("scale", Nbt::Double(0.05))];
            fields.extend(own.iter().cloned());
            let feature = [("type", text("minecraft:simple_block")), ("to_place", compound(&fields))];
            let read = load_command(w, &feature);
            assert!(read.is_ok(), "{kind} {seed:?}: {:?}", read.err());
        }
    }
}

/// The fluid of a spring: a source unless its properties say it flows, then of the level they give; a
/// full flowing one falls.
#[test]
fn a_spring_places_the_fluid_state_written() {
    let Some(w) = world_data() else { return };
    let cases = [
        (r#""minecraft:water""#, "water[level=0]"),
        (r#""minecraft:water", "properties": {"source": "true", "level": "3"}"#, "water[level=0]"),
        (r#""minecraft:water", "properties": {"source": "false"}"#, "water[level=8]"),
        (r#""minecraft:water", "properties": {"source": "false", "level": "7"}"#, "water[level=1]"),
        (r#""lava", "properties": {"source": "false", "level": "2"}"#, "lava[level=6]"),
        (r#""lava", "properties": {"source": "no", "level": "9"}"#, "lava[level=0]"),
    ];
    for (fluid, expected) in cases {
        let json =
            format!(r#"{{"type": "minecraft:spring_feature", "state": {{"id": {fluid}}}, "valid_blocks": "minecraft:stone"}}"#);
        let Ok(Feature::Spring(s)) = load(w, &json) else { panic!("{json}") };
        assert_eq!(s.state, state(&w.blocks, expected), "{fluid}");
    }
}

/// What the game refuses when it reads a definition: a required field left out, a value out of its
/// bounds, a block or a list that cannot do. Before: replaced by a default, or kept as it was.
#[test]
fn incomplete_or_out_of_bounds_definitions_are_refused() {
    let Some(w) = world_data() else { return };
    let stone = r#"{"id": "minecraft:stone"}"#;
    let air = r#"{"type": "minecraft:matching_blocks", "blocks": "minecraft:air"}"#;
    let ore = |rest: &str| format!(r#"{{"type": "minecraft:ore", "targets": []{rest}}}"#);
    let column = |rest: &str| {
        format!(r#"{{"type": "minecraft:block_column", "allowed_placement": {air}, "layers": []{rest}}}"#)
    };
    let choice = |weight: &str| {
        let provider = format!(r#"{{"type": "minecraft:weighted", "entries": [{{"data": {stone}, "weight": {weight}}}]}}"#);
        format!(r#"{{"type": "minecraft:simple_block", "to_place": {provider}}}"#)
    };
    let cases = [
        (r#"{"type": "minecraft:end_gateway", "exact": false}"#.to_owned(), true),
        (r#"{"type": "minecraft:end_gateway"}"#.to_owned(), false),
        (column(r#", "direction": "up", "prioritize_tip": true"#), true),
        (column(r#", "direction": "up""#), false),
        (column(r#", "prioritize_tip": true"#), false),
        (ore(r#", "size": 64, "discard_chance_on_air_exposure": 0.0"#), true),
        (ore(r#", "size": 65, "discard_chance_on_air_exposure": 0.0"#), false),
        (ore(r#", "size": 64, "discard_chance_on_air_exposure": 1.5"#), false),
        (ore(r#", "size": 64"#), false),
        (choice("1"), true),
        (choice("0"), false),
        (choice("-1"), false),
        (r#"{"type": "minecraft:end_spike"}"#.to_owned(), false),
        (r#"{"type": "minecraft:nope"}"#.to_owned(), false),
    ];
    for (json, accepted) in cases {
        let read = crate::decor::check_feature(&w.decor, &w.blocks, &crate::json::parse(&json).expect("json"));
        assert_eq!(read.is_ok(), accepted, "{json}: {read:?}");
    }
}

/// The processors of an inline template feature, each with what it needs, and every list of the
/// game. Before: a rule or a processor that did not read was left out.
#[test]
fn processors_are_read_whole() {
    let Some(w) = world_data() else { return };
    let read = |processors: &str| {
        let templates = r#"[{"data": {"id": "minecraft:fossil/skull_1"}, "weight": 1}]"#;
        let json = format!(r#"{{"type": "minecraft:template", "templates": {templates}, "processors": {processors}}}"#);
        crate::decor::check_feature(&w.decor, &w.blocks, &crate::json::parse(&json).expect("json"))
    };
    let rule = |output: &str| {
        let always = r#"{"predicate_type": "minecraft:always_true"}"#;
        format!(
            r#"[{{"processor_type": "minecraft:rule", "rules": [{{"input_predicate": {always},
                "location_predicate": {always}{output}}}]}}]"#
        )
    };
    let cases = [
        ("[]".to_owned(), true),
        (rule(r#", "output_state": {"id": "minecraft:stone"}"#), true),
        (rule(""), false),
        (r#"[{"processor_type": "minecraft:block_rot", "integrity": 0.5}]"#.to_owned(), true),
        (r#"[{"processor_type": "minecraft:block_rot"}]"#.to_owned(), false),
        (r#"[{"processor_type": "minecraft:protected_blocks", "value": "minecraft:stone"}]"#.to_owned(), true),
        (r#"[{"processor_type": "minecraft:protected_blocks"}]"#.to_owned(), false),
        (r#"[{"processor_type": "minecraft:nope"}]"#.to_owned(), false),
        (r#""minecraft:nope""#.to_owned(), false),
    ];
    for (processors, accepted) in cases {
        let read = read(&processors);
        assert_eq!(read.is_ok(), accepted, "{processors}: {read:?}");
    }
    for id in w.decor.ids("processor_list") {
        let list = String::from_utf8_lossy(w.decor.raw("processor_list", &id).expect("list"));
        read(&list).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// The two optional parts of a rule fall back when they do not read: any position, block entity
/// left alone. Before: a linear condition with a wrong field kept its kind with zeros, and a
/// change named without its namespace was ignored.
#[test]
fn optional_parts_of_a_rule_fall_back_to_their_default() {
    use crate::structure_place::{BeMod, PRule, PosPred, Proc, ProcLists};
    let Some(w) = world_data() else { return };
    let lists = ProcLists::new(&w.decor);
    let rule = |rest: &str| -> Option<PRule> {
        let always = r#"{"predicate_type": "always_true"}"#;
        let json = format!(
            r#"[{{"processor_type": "rule", "rules": [{{"input_predicate": {always}, "location_predicate": {always},
                "output_state": {{"id": "minecraft:stone"}}, {rest}}}]}}]"#
        );
        match lists.get(&crate::json::parse(&json).expect("json"), &w.blocks).first() {
            Some(Proc::Rules(rules)) => rules.first().cloned(),
            _ => None,
        }
    };
    let position = |kind: &str, fields: &str| {
        rule(&format!(r#""position_predicate": {{"predicate_type": "{kind}", {fields}}}"#)).map(|r| r.pos)
    };
    let good = r#""min_dist": 0, "max_dist": 8, "max_chance": 0.5"#;
    assert!(matches!(position("linear_pos", good), Some(PosPred::Linear(0.0, 0.5, 0, 8, 3))));
    assert!(matches!(position("axis_aligned_linear_pos", good), Some(PosPred::Linear(0.0, 0.5, 0, 8, 1))));
    for wrong in [r#""max_dist": "8""#, r#""max_dist": 8, "min_chance": "a""#, r#""max_dist": 8, "axis": "w""#] {
        assert!(matches!(position("axis_aligned_linear_pos", wrong), Some(PosPred::Always)), "{wrong}");
    }
    assert!(matches!(position("nope", good), Some(PosPred::Always)));
    // The game fails on an empty range, whatever the default.
    assert!(position("linear_pos", r#""min_dist": 8, "max_dist": 8"#).is_none());

    let change = |fields: &str| rule(&format!(r#""block_entity_modifier": {{{fields}}}"#)).expect("rule").modifier;
    for prefix in ["", "minecraft:"] {
        assert!(matches!(change(&format!(r#""type": "{prefix}clear""#)), BeMod::Clear));
        let data = change(&format!(r#""type": "{prefix}append_static", "data": {{"a": 1}}"#));
        assert!(matches!(data, BeMod::Static(Nbt::Compound(f)) if f.len() == 1));
        let loot = change(&format!(r#""type": "{prefix}append_loot", "loot_table": "{prefix}chests/a""#));
        assert!(matches!(loot, BeMod::Loot(t) if t == "minecraft:chests/a"));
    }
    for wrong in [r#""type": "append_static""#, r#""type": "append_static", "data": 1"#, r#""type": "append_loot""#] {
        assert!(matches!(change(wrong), BeMod::Pass), "{wrong}");
    }
}

/// Every feature of the game reads, and none is of a type left out.
#[test]
fn every_feature_of_the_game_is_known() {
    let Some(w) = world_data() else { return };
    let ids = w.decor.ids("feature");
    assert!(ids.len() > 200, "{}", ids.len());
    for id in ids {
        crate::decor::check_feature(&w.decor, &w.blocks, &Json::Str(id.clone())).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// The exit portal of the End, closed then open over it. Before: a feature of an unknown type.
#[test]
fn end_podium_is_closed_then_open() {
    let Some(w) = world_data() else { return };
    let b = &w.blocks;
    let mut c = chunks(|_| b.default_state(b.k.air));
    let at = [8, 70, 8];
    place(w, &mut c, |cx| {
        assert!(crate::feature_end::end_podium(cx, at, false));
        let name = |cx: &Ctx, d: [i32; 3]| cx.r.get_p([at[0] + d[0], at[1] + d[1], at[2] + d[2]]);
        assert_eq!(name(cx, [1, 0, 1]), state(b, "air"));
        for (d, block) in [([3, 0, 0], "bedrock"), ([0, 3, 0], "bedrock"), ([2, -1, 0], "bedrock"), ([3, -1, 1], "end_stone")] {
            assert_eq!(name(cx, d), state(b, block), "{d:?}");
        }
        assert_eq!(name(cx, [0, 2, -1]), state(b, "wall_torch[facing=north]"));
        assert_eq!(name(cx, [1, 2, 0]), state(b, "wall_torch[facing=east]"));
        assert!(crate::feature_end::end_podium(cx, at, true));
        assert_eq!(name(cx, [1, 0, 1]), state(b, "end_portal"));
        assert_eq!(name(cx, [0, 0, 0]), state(b, "bedrock"), "the pillar stays");
    });
}

/// The bonus chest lands on the surface of the chunk with its loot and four torches. Before:
/// nothing was placed.
#[test]
fn bonus_chest_stands_on_the_surface_with_its_torches() {
    let Some(w) = world_data() else { return };
    let b = &w.blocks;
    let mut c = chunks(|y| b.default_state(if y < 64 { b.k.stone } else { b.k.air }));
    c.iter_mut().for_each(|c| c.prime_final_heightmaps(b));
    let at = place(w, &mut c, |cx| {
        assert!(crate::feature_basic::bonus_chest(cx, &mut DecoRng::xoroshiro(5), [3, 100, 3]));
        let cells = (0..256).map(|i| [i & 15, 64, i >> 4]);
        let at = cells.clone().find(|&p| b.is(cx.r.get_p(p), b.k.chest)).expect("chest");
        for d in Dir::NESW {
            assert_eq!(cx.r.get_p(crate::decor_region::add(at, d)), state(b, "torch"), "{d:?}");
        }
        at
    });
    let loot = c.iter().flat_map(|c| &c.be_data).find(|(p, _)| *p == at).expect("contents");
    assert!(matches!(loot.1, crate::decor_region::BeData::Loot { table: "minecraft:chests/spawn_bonus_chest", .. }));
}

/// The first target that accepts a block decides alone: refused for its contact with the air, the
/// cell is left as it is. The next target used to try its own luck.
#[test]
fn the_first_target_of_a_vein_decides_alone() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let (stone, first, second) = (state(b, "stone"), state(b, "coal_ore"), state(b, "iron_ore"));
    let target = |state| OreTarget { rule: Rule::Block(b.block(stone)), state };
    let vein = Ore { targets: vec![target(first), target(second)], size: 33, discard: 0.5 };
    // Every stone layer touches the air.
    let run = |feature: fn(&mut Ctx, &Ore, &mut DecoRng, [i32; 3]) -> bool| {
        let mut ch = chunks(|y| if y < 80 && y % 2 == 0 { stone } else { 0 });
        for c in &mut ch {
            c.heights = [[320; 256]; 6];
        }
        for seed in 0..20 {
            place(w, &mut ch, |cx| feature(cx, &vein, &mut DecoRng::xoroshiro(seed), [8, 40, 8]));
        }
        let count = |s| ch.iter().flat_map(|c| &c.blocks).filter(|&&c| c == s).count();
        (count(first), count(second))
    };
    for (name, feature) in [
        ("vein", crate::feature_basic::ore as fn(&mut Ctx, &Ore, &mut DecoRng, [i32; 3]) -> bool),
        ("scattered", crate::feature_basic::scattered_ore),
    ] {
        let (a, z) = run(feature);
        assert!(a > 20, "{name}: {a} blocks of the first target");
        assert_eq!(z, 0, "{name}: blocks of the second target");
    }
}

/// Clusters of a single side: icicles hang from the ceiling alone, the cell that holds them is
/// "attached", and those that stop at water never grow in it.
#[test]
fn a_cluster_keeps_to_its_side() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let json = |mode: &str, water: bool| {
        format!(
            r#"{{"type": "minecraft:speleothem_cluster", "base_block": "minecraft:packed_ice",
            "pointed_block": "minecraft:icicle", "replaceable_blocks": [], "floor_to_ceiling_search_range": 32,
            "height": 3, "radius": 3, "max_stalagmite_stalactite_height_diff": 1, "height_deviation": 1,
            "speleothem_block_layer_thickness": 1, "density": 1.0, "wetness": 0.0,
            "chance_of_speleothem_at_max_distance_from_center": 1.0,
            "max_distance_from_edge_affecting_chance_of_speleothem": 1,
            "max_distance_from_center_affecting_height_bias": 1,
            "placement_options": {{"placement_mode": "{mode}", "base_block_transformer": "set_attached",
            "allow_water_placement": {water}}}}}"#
        )
    };
    let (ice, water, icicle) = (state(b, "packed_ice"), state(b, "water"), state(b, "icicle"));
    let attached = b.p.attached;
    // Heights of the icicles, and of those marked, in a cave from y = 60 to 69 filled with `inside`.
    let run = |mode: &str, in_water: bool, inside: State| {
        let Feature::SpeleothemCluster(c) = load(w, &json(mode, in_water)).expect("feature") else { panic!("cluster") };
        let mut ch = chunks(|y| if (60..70).contains(&y) { inside } else { ice });
        place(w, &mut ch, |cx| crate::feature_cave::speleothem_cluster(cx, &c, &mut DecoRng::xoroshiro(1), [8, 65, 8]));
        let (mut all, mut held) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        for c in &ch {
            for (i, &s) in c.blocks.iter().enumerate().filter(|(_, s)| b.block(**s) == b.block(icicle)) {
                let y = (i >> 8) as i32 - 64;
                all.insert(y);
                if b.get_bool(s, attached) == Some(true) {
                    held.insert(y);
                }
            }
        }
        (all, held)
    };
    let (all, held) = run("ceiling_only", false, 0);
    assert_eq!((all.last(), held), (Some(&69), [69].into()), "from the ceiling");
    assert!(*all.first().expect("icicles") >= 65, "too long: {all:?}");
    let (all, held) = run("floor_only", false, 0);
    assert_eq!((all.first(), held), (Some(&60), [60].into()), "from the floor");
    assert!(*all.last().expect("icicles") <= 64, "too long: {all:?}");
    let (_, held) = run("floor_and_ceiling", false, 0);
    assert_eq!(held, [60, 69].into(), "both sides");
    assert!(run("ceiling_only", false, water).0.is_empty(), "grown in water");
    assert!(!run("ceiling_only", true, water).0.is_empty(), "nothing in water");
    assert!(load(w, &json("walls", true)).is_err());
}

/// A crevasse opens the ice of a flat floor: brittle ice over it, water at the bottom, and never
/// deeper than its depth. The blocks themselves are compared with the game by `tests/decor_ref.rs`.
#[test]
fn a_crevasse_is_closed_by_brittle_ice_over_water() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let Feature::Crevasse(c) = load(w, r#""minecraft:ice_crevasse""#).expect("feature") else { panic!("crevasse") };
    let (ice, brittle, water) = (state(b, "packed_ice"), state(b, "brittle_ice"), state(b, "water"));
    let mut opened = 0;
    for seed in 0..10 {
        let mut ch = chunks(|y| if y < 64 { ice } else { 0 });
        if !place(w, &mut ch, |cx| crate::feature_ice::crevasse(cx, &c, &mut DecoRng::xoroshiro(seed), [8, 63, 8])) {
            continue;
        }
        opened += 1;
        let mut columns = 0;
        for c in &ch {
            for (x, z) in (0..256).map(|i| (i & 15, i >> 4)) {
                let at = |y: i32| c.blocks[((y + 64) * 256 + z * 16 + x) as usize];
                assert_eq!(at(64), 0, "above the floor");
                if at(63) == ice {
                    continue;
                }
                columns += 1;
                assert_eq!(at(63), brittle, "seed {seed}");
                let bottom = (0..63).rev().find(|&y| at(y) == ice).expect("bottom") + 1;
                assert!(64 - bottom <= 10, "seed {seed}: {} deep", 64 - bottom);
                // Air, then water down to the bottom: 4 to 6 blocks under the floor at the highest.
                for y in bottom..63 {
                    assert!(at(y) == 0 || at(y) == water, "seed {seed}, y = {y}");
                    assert!(at(y) == 0 || y <= 59, "seed {seed}: water at {y}");
                    assert!(at(y) == water || y > 57, "seed {seed}: air at {y}");
                }
            }
        }
        assert!(columns >= 10, "seed {seed}: {columns} columns");
    }
    assert!(opened >= 5, "{opened} crevasses out of 10");
}

/// The sizes of a cuboid count its blocks: they used to be the offset of its last block.
#[test]
fn the_sizes_of_a_cuboid_count_its_blocks() {
    let Some(w) = world_data() else { return };
    let mut ch = chunks(|_| 0);
    let mut cells = |edges, interior| {
        let m = crate::placement::Modifier::Cuboid { xz: IntP::Const(3), y: IntP::Const(3), edges, interior };
        let mut out = Vec::new();
        place(w, &mut ch, |cx| m.apply(cx, &mut DecoRng::xoroshiro(1), [5, 70, 9], None, &mut out));
        out
    };
    let all = cells(true, true);
    assert_eq!((all.len(), all[0], all[1], all[26]), (27, [5, 70, 9], [5, 70, 10], [7, 72, 11]));
    // Without its edges nor its inside, the centre of each face is left.
    assert_eq!(cells(false, false).len(), 6);
}
