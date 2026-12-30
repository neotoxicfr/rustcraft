//! Registries of a server or of a data pack: which timelines are refused, what the entries sent
//! with their contents become, and what the entries sent by name alone keep.

use serde_json::{Value, json};

use crate::prepare::timeline_from_json;
use crate::{EnvOp, VersionData, WorldEntries, check_world_timelines, resolve_timelines};

const CLOCK: &str = "minecraft:overworld";

fn keys(ticks: &[u32]) -> Value {
    ticks.iter().map(|t| json!({ "ticks": t, "value": 1.0 })).collect()
}

fn with_track(period: Option<u32>, track: Value) -> Value {
    let mut v = json!({ "clock": CLOCK, "tracks": { "minecraft:visual/star_brightness": track } });
    if let Some(period) = period {
        v["period_ticks"] = json!(period);
    }
    v
}

fn read(period: Option<u32>, ticks: &[u32]) -> bool {
    timeline_from_json("t:x", &with_track(period, json!({ "keyframes": keys(ticks) }))).is_ok()
}

/// The rules on the keys of a track, limit cases included.
#[test]
fn the_keys_of_a_track_are_checked() {
    assert!(read(Some(24000), &[0, 6000, 12000]));
    assert!(read(Some(24000), &[0, 24000]), "a key may stand on the period");
    assert!(!read(Some(24000), &[0, 24001]), "outside the period");
    assert!(read(None, &[0, 1_000_000]), "no period: no bound");
    assert!(!read(Some(24000), &[6000, 0]), "not ordered");
    assert!(!read(Some(24000), &[]), "no key");
    assert!(read(None, &[0, 100, 100, 100, 200]), "three keys on one tick");
    assert!(!read(None, &[0, 100, 100, 100, 100]), "four keys on one tick");
    // Counted from the last key's tick: a track holding one tick alone allows only two.
    assert!(read(None, &[100, 100]));
    assert!(!read(None, &[100, 100, 100]), "three keys, all on one tick");
}

/// Bounds of the numbers of a keyframe: those of the attribute for a value given as is, none for
/// what is added to it, and 0 to 1 for the opacity and the two settings of the blend to gray.
#[test]
fn the_values_of_a_keyframe_stay_in_their_bounds() {
    let read = |attr: &str, modifier: &str, value: Value| {
        let track = json!({ "modifier": modifier, "keyframes": [{ "ticks": 0, "value": value }] });
        timeline_from_json("t:x", &json!({ "clock": CLOCK, "tracks": { attr: track } })).is_ok()
    };
    for (attr, good, wrong) in [
        ("visual/star_brightness", 1.0, 1.01),
        ("minecraft:visual/sky_light_factor", 0.0, -0.01),
        ("audio/music_volume", 0.5, 2.0),
        ("gameplay/sky_light_level", 15.0, 15.5),
        ("minecraft:gameplay/turtle_egg_hatch_chance", 1.0, 1.5),
        ("gameplay/creature_world_gen_spawn_probability", 0.99, 1.0),
        ("visual/fog_end_distance", 5000.0, -1.0),
    ] {
        assert!(read(attr, "override", json!(good)), "{attr} {good}");
        assert!(!read(attr, "override", json!(wrong)), "{attr} {wrong}");
        assert!(read(attr, "add", json!(wrong)), "{attr} + {wrong}");
    }
    assert!(read("visual/fog_start_distance", "override", json!(-8.0)), "no bound");
    let blend = |alpha: Value| read("visual/cloud_height", "alpha_blend", json!({ "value": 300.0, "alpha": alpha }));
    assert!(blend(json!(1.0)) && !blend(json!(1.5)) && !blend(json!("half")));
    let gray = |b: f32, f: f32| read("visual/sky_color", "blend_to_gray", json!({ "brightness": b, "factor": f }));
    assert!(gray(0.0, 1.0) && !gray(1.5, 0.5) && !gray(0.5, -0.5));
}

/// Curves, period and time markers.
#[test]
fn curves_period_and_markers_are_checked() {
    let curve = |ease: Value| {
        timeline_from_json("t:x", &with_track(None, json!({ "keyframes": keys(&[0, 10]), "ease": ease }))).is_ok()
    };
    assert!(curve(json!("in_back")) && curve(json!("constant")) && curve(json!("linear")));
    assert!(!curve(json!("in_bakc")), "unknown name");
    assert!(curve(json!({ "cubic_bezier": [0.0, -3.0, 1.0, 4.0] })), "the ordinates are free");
    assert!(!curve(json!({ "cubic_bezier": [1.5, 0.0, 1.0, 1.0] })), "abscissa out of range");
    assert!(!curve(json!({ "cubic_bezier": [0.0, 0.0, 1.0] })), "three numbers");

    let marked = |ticks: u32| {
        timeline_from_json("t:x", &json!({ "clock": CLOCK, "period_ticks": 100, "time_markers": { "t:m": ticks } }))
            .is_ok()
    };
    assert!(marked(99) && !marked(100), "a marker stays before the period");
    assert!(timeline_from_json("t:x", &json!({ "clock": CLOCK, "period_ticks": 0 })).is_err());
    assert!(timeline_from_json("t:x", &json!({ "period_ticks": 10 })).is_err(), "no clock");
}

/// The attribute of a track exists, its modifier belongs to the attribute's type and its values
/// are readable, for the attributes nothing here uses too.
#[test]
fn the_attribute_of_a_track_and_its_modifier_are_checked() {
    let track = |attr: &str, modifier: &str, value: Value| {
        let track = json!({ "modifier": modifier, "keyframes": [{ "ticks": 0, "value": value }] });
        timeline_from_json("t:x", &json!({ "clock": CLOCK, "tracks": { attr: track } })).map(|t| t.tracks.len())
    };
    assert_eq!(track("minecraft:visual/star_brightness", "maximum", json!(0.5)).unwrap(), 1);
    assert_eq!(track("visual/has_sky_occluder", "or", json!(true)).unwrap(), 1);
    assert_eq!(track("gameplay/creaking_active", "or", json!(true)).unwrap(), 0, "known, not kept");
    assert_eq!(track("gameplay/villager_activity", "override", json!("minecraft:work")).unwrap(), 0);
    assert_eq!(track("visual/ambient_particles", "append", json!([])).unwrap(), 0);
    for (attr, modifier, value, why) in [
        ("visual/star_brightnes", "override", json!(0.5), "unknown attribute"),
        ("t:visual/star_brightness", "override", json!(0.5), "another namespace"),
        ("visual/star_brightness", "or", json!(0.5), "modifier of the booleans"),
        ("visual/sky_color", "maximum", json!("#ffffff"), "modifier of the numbers"),
        ("gameplay/villager_activity", "add", json!("minecraft:work"), "no modifier but override"),
        ("gameplay/creaking_active", "ore", json!(true), "unknown modifier"),
        ("gameplay/creaking_active", "or", json!("yes"), "unreadable value"),
    ] {
        assert!(track(attr, modifier, value).is_err(), "{attr} {modifier}: {why}");
    }
}

/// One marker given two times of the same clock refuses a world, not the registry of a server; on
/// two clocks it refuses nothing.
#[test]
fn a_marker_is_defined_once_per_clock_of_a_world() {
    let timeline = |clock: &str| json!({ "clock": clock, "time_markers": { "t:noon": 5 } });
    let world = |second: &str| [("t:a".to_owned(), timeline("t:c")), ("t:b".to_owned(), timeline(second))];
    assert!(check_world_timelines(&world("t:c")).is_err());
    assert!(check_world_timelines(&world("t:d")).is_ok());
    let sent = world("t:c").map(|(name, v)| (name, Some(v))).to_vec();
    assert_eq!(resolve_timelines(&sent, &VersionData::default()).unwrap().len(), 2);
}

/// Contents sent are read, whatever the entry's name; an entry sent by name alone is the game's.
#[test]
fn contents_received_replace_the_games() {
    let Some(base) = rc_testdata_version() else { return };
    let own = base.world_types();
    let plains = own.biomes.iter().find(|b| b.name == "minecraft:plains").unwrap().clone();
    let entries = WorldEntries {
        dimension_types: vec![
            ("minecraft:the_nether".into(), None),
            (
                "t:void".into(),
                Some(json!({ "min_y": 0, "height": 256, "skybox": "end", "has_skylight": 0, "has_ceiling": 1,
                    "ambient_light": 0.5, "timelines": "#t:mine", "default_clock": "t:clock",
                    "attributes": { "minecraft:gameplay/water_evaporates": 1 } })),
            ),
        ],
        biomes: vec![
            ("minecraft:desert".into(), None),
            (
                "minecraft:plains".into(),
                Some(json!({ "temperature": 2.0, "downfall": 0.0, "has_precipitation": 0,
                    "effects": { "water_color": "#00ff00", "grass_color": "#ff0000" } })),
            ),
        ],
        timelines: vec![("t:one".into(), Some(json!({ "clock": "t:clock" }))), ("t:two".into(), Some(json!({ "clock": "t:clock" })))],
        timeline_tags: vec![("t:mine".into(), vec![1]), ("minecraft:in_nether".into(), vec![0])],
        clocks: vec!["t:clock".into()],
    };
    let types = entries.resolve(&base).expect("valid registries");

    // The game's own type, under the tag received.
    let mut nether = own.dimension_types.iter().find(|t| t.name == "minecraft:the_nether").unwrap().clone();
    nether.timelines = vec!["t:one".into()];
    assert_eq!(types.dimension_types[0], nether);
    let void = &types.dimension_types[1];
    assert_eq!((void.min_y, void.height, void.skybox), (0, 256, 2));
    assert!(!void.has_skylight && void.has_ceiling);
    assert_eq!((void.ambient_light, void.default_clock.as_str()), (0.5, "t:clock"));
    assert_eq!(void.timelines, ["t:two"]);
    let evaporates = void.attributes.iter().find(|e| e.attr == "gameplay/water_evaporates").expect("attribute read");
    assert_eq!((evaporates.op, evaporates.arg[0]), (EnvOp::Override, 1.0));

    assert_eq!(Some(&types.biomes[0]), own.biomes.iter().find(|b| b.name == "minecraft:desert"));
    let changed = &types.biomes[1];
    assert_eq!((changed.grass_color, changed.water_color), (Some(0xff_0000), 0x00_ff00));
    assert!(!changed.has_precipitation && plains.has_precipitation);
    assert_eq!(types.timelines.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["t:one", "t:two"]);
}

/// Every entry sent by name alone: the world of the game itself.
#[test]
fn known_entries_alone_give_the_games_own_types() {
    let Some(base) = rc_testdata_version() else { return };
    let own = base.world_types();
    let named = |names: Vec<&String>| names.into_iter().map(|n| (n.clone(), None)).collect();
    let ids = |t: &crate::DimensionType| {
        t.timelines.iter().map(|id| own.timelines.iter().position(|t| &t.name == id).unwrap() as i32).collect()
    };
    let tag = |name: &str, of: &str| {
        (format!("minecraft:{name}"), ids(own.dimension_types.iter().find(|t| t.name == of).unwrap()))
    };
    let mut entries = WorldEntries {
        dimension_types: named(own.dimension_types.iter().map(|t| &t.name).collect()),
        biomes: named(own.biomes.iter().map(|b| &b.name).collect()),
        timelines: named(own.timelines.iter().map(|t| &t.name).collect()),
        timeline_tags: vec![
            tag("in_overworld", "minecraft:overworld"),
            tag("in_nether", "minecraft:the_nether"),
            tag("in_end", "minecraft:the_end"),
        ],
        clocks: vec!["minecraft:overworld".into(), "minecraft:the_end".into()],
    };
    assert!(entries.resolve(&base).unwrap() == own);
    // Their tags are looked up like those of any type.
    entries.timeline_tags.remove(1);
    let why = entries.resolve(&base).expect_err("accepted").to_string();
    assert!(why.contains("minecraft:the_nether") && why.contains("minecraft:in_nether"), "{why}");
}

/// A clock, a timeline or a timeline tag that nothing declares refuses the registries, with the
/// name of what asks for it: the game leaves no reference without its entry.
#[test]
fn every_name_of_a_clock_or_a_timeline_is_declared() {
    let base = VersionData::default();
    let entries = |clock: &str, more: Value| {
        let mut kind = json!({ "min_y": 0, "height": 256 });
        kind.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        WorldEntries {
            dimension_types: vec![("t:kind".into(), Some(kind))],
            timelines: vec![("t:pulse".into(), Some(json!({ "clock": clock })))],
            timeline_tags: vec![("t:none".into(), Vec::new())],
            clocks: vec!["t:clock".into()],
            ..WorldEntries::default()
        }
    };
    let accepted = json!({ "default_clock": "t:clock", "timelines": ["t:pulse"] });
    assert!(entries("t:clock", accepted).resolve(&base).is_ok());
    assert!(entries("t:clock", json!({ "timelines": "#t:none" })).resolve(&base).is_ok(), "empty tag");
    for (clock, more, who, missing) in [
        ("t:lost", json!({}), "t:pulse", "t:lost"),
        ("clock", json!({}), "t:pulse", "minecraft:clock"),
        ("t:clock", json!({ "default_clock": "t:lost" }), "t:kind", "t:lost"),
        ("t:clock", json!({ "default_clock": 5 }), "t:kind", "default_clock"),
        ("t:clock", json!({ "timelines": "t:lost" }), "t:kind", "t:lost"),
        ("t:clock", json!({ "timelines": "#t:lost" }), "t:kind", "t:lost"),
        ("t:clock", json!({ "timelines": ["#t:none"] }), "t:kind", "tag in the list"),
    ] {
        let why = entries(clock, more).resolve(&base).expect_err("accepted").to_string();
        assert!(why.contains(who) && why.contains(missing), "{why}");
    }
}

/// Data of the target version, absent from a machine without the game.
fn rc_testdata_version() -> Option<VersionData> {
    crate::load_cached(crate::game::VERSION)
}
