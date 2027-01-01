//! Registries a server sends before the world is entered: the contents of its own dimension types,
//! biomes and timelines are kept and read, an invalid timeline ends the connection.

use super::network_thread_tests::{in_play, memory_link};
use super::*;
use rc_proto::nbt::Nbt;

fn string(w: &mut Vec<u8>, s: &str) {
    write_varint(w, s.len() as i32);
    w.extend_from_slice(s.as_bytes());
}

/// Body of a registry packet.
fn registry(name: &str, entries: &[(&str, Option<Nbt>)]) -> Vec<u8> {
    let mut w = Vec::new();
    string(&mut w, name);
    write_varint(&mut w, entries.len() as i32);
    for (id, contents) in entries {
        string(&mut w, id);
        w.push(u8::from(contents.is_some()));
        if let Some(contents) = contents {
            rc_proto::nbt::write(&mut w, Some(contents));
        }
    }
    w
}

fn compound(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.into())
}

fn timeline(ease: &str) -> Nbt {
    let key = |ticks: i32| compound(vec![("ticks", Nbt::Int(ticks)), ("value", Nbt::Float(1.0))]);
    let track = compound(vec![("ease", text(ease)), ("keyframes", Nbt::List(vec![key(0), key(100)]))]);
    compound(vec![
        ("clock", text("minecraft:overworld")),
        ("tracks", compound(vec![("minecraft:visual/star_brightness", track)])),
    ])
}

#[test]
fn contents_sent_by_the_server_are_in_force() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (link, seq, _events) = memory_link(&data);
    let cfg = Config::default();
    let mut conn = in_play(&cfg, &link, &data);
    let mut out = Emit::new(&seq);
    let effects = compound(vec![("water_color", Nbt::Int(0x00_00ff)), ("grass_color", text("#ff0000"))]);
    let plains = compound(vec![
        ("temperature", Nbt::Float(0.8)),
        ("downfall", Nbt::Float(0.4)),
        ("has_precipitation", Nbt::Byte(0)),
        ("effects", effects),
    ]);
    let void = compound(vec![
        ("min_y", Nbt::Int(0)),
        ("height", Nbt::Int(256)),
        ("skybox", text("end")),
        ("timelines", text("#t:mine")),
    ]);
    let mut tags = Vec::new();
    write_varint(&mut tags, 1);
    string(&mut tags, "minecraft:timeline");
    write_varint(&mut tags, 2);
    for tag in ["t:mine", "minecraft:in_overworld"] {
        string(&mut tags, tag);
        write_varint(&mut tags, 1);
        write_varint(&mut tags, 0);
    }
    for body in [
        registry("minecraft:dimension_type", &[("minecraft:overworld", None), ("t:void", Some(void))]),
        registry("minecraft:worldgen/biome", &[("minecraft:plains", Some(plains)), ("minecraft:desert", None)]),
        registry("minecraft:timeline", &[("t:night", Some(timeline("in_back")))]),
        registry("minecraft:world_clock", &[("minecraft:overworld", None)]),
    ] {
        conn.registry_data(&mut Reader::new(&body), &mut out).expect("registry accepted");
    }
    conn.update_tags(&mut Reader::new(&tags)).expect("tags accepted");

    let types = conn.received.resolve(&data).expect("valid registries");
    let own = data.world_types();
    assert_eq!(types.dimension_types[0].name, "minecraft:overworld");
    assert_eq!(types.dimension_types[0].attributes, own.dimension_types.iter().find(|t| t.name == "minecraft:overworld").unwrap().attributes);
    assert_eq!((types.dimension_types[1].skybox, types.dimension_types[1].height), (2, 256));
    assert_eq!(types.dimension_types[1].timelines, ["t:night"]);
    assert_eq!((types.biomes[0].grass_color, types.biomes[0].water_color), (Some(0xff_0000), 0x00_00ff));
    assert!(!types.biomes[0].has_precipitation);
    assert_eq!(Some(&types.biomes[1]), own.biomes.iter().find(|b| b.name == "minecraft:desert"));
    let night = &types.timelines[0];
    assert_eq!((night.name.as_str(), night.tracks.len(), night.tracks[0].keys.len()), ("t:night", 1, 2));
    assert!(matches!(night.tracks[0].ease, rc_data::Ease::Named(_)), "curve lost: {:?}", night.tracks[0].ease);
}

/// Two timelines giving two times to one marker of one clock are refused by a world alone: the
/// game enters a server that sends them.
#[test]
fn a_marker_sent_twice_does_not_end_the_connection() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (link, seq, _events) = memory_link(&data);
    let cfg = Config::default();
    let mut conn = in_play(&cfg, &link, &data);
    let mut out = Emit::new(&seq);
    let marked = |ticks: i32| {
        let markers = compound(vec![("minecraft:noon", Nbt::Int(ticks))]);
        Some(compound(vec![("clock", text("minecraft:overworld")), ("time_markers", markers)]))
    };
    let body = registry("minecraft:timeline", &[("minecraft:day", None), ("t:a", marked(5)), ("t:b", marked(7))]);
    conn.registry_data(&mut Reader::new(&body), &mut out).expect("registry accepted");
    let clocks = registry("minecraft:world_clock", &[("minecraft:overworld", None)]);
    conn.registry_data(&mut Reader::new(&clocks), &mut out).expect("registry accepted");
    let types = conn.received.resolve(&data).expect("entered");
    assert_eq!(types.timelines.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["minecraft:day", "t:a", "t:b"]);
}

/// A server whose timeline names a clock it does not declare is not entered.
#[test]
fn an_undeclared_clock_ends_the_connection() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (link, seq, _events) = memory_link(&data);
    let cfg = Config::default();
    let mut conn = in_play(&cfg, &link, &data);
    let mut out = Emit::new(&seq);
    let pulse = Some(compound(vec![("clock", text("t:clock"))]));
    let mut resolved = |clocks: &[(&str, Option<Nbt>)]| {
        for body in [registry("minecraft:timeline", &[("t:pulse", pulse.clone())]), registry("minecraft:world_clock", clocks)] {
            conn.registry_data(&mut Reader::new(&body), &mut out).expect("registry accepted");
        }
        conn.received.resolve(&data).map(|types| types.timelines.len()).map_err(|e| e.to_string())
    };
    let refused = resolved(&[("minecraft:overworld", None)]);
    assert!(matches!(&refused, Err(why) if why.contains("t:pulse") && why.contains("t:clock")), "{refused:?}");
    assert_eq!(resolved(&[("minecraft:overworld", None), ("t:clock", Some(compound(vec![])))]), Ok(1));
}

/// The game never repairs a timeline: the registry it is in is refused, and the connection with it.
#[test]
fn an_invalid_timeline_ends_the_connection() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (link, seq, _events) = memory_link(&data);
    let cfg = Config::default();
    let mut conn = in_play(&cfg, &link, &data);
    let mut out = Emit::new(&seq);
    let body = registry("minecraft:timeline", &[("t:bad", Some(timeline("no_such_curve")))]);
    let refused = conn.registry_data(&mut Reader::new(&body), &mut out);
    assert!(matches!(&refused, Err(Error::Invalid(why)) if why.contains("t:bad")), "{refused:?}");
}

/// A block sound set the game cannot read ends the connection with the game's own reason; the
/// limits themselves, and an unknown sound described in place, do not.
#[test]
fn an_invalid_block_sound_set_ends_the_connection() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (link, seq, _events) = memory_link(&data);
    let cfg = Config::default();
    let mut conn = in_play(&cfg, &link, &data);
    let mut out = Emit::new(&seq);
    let mut received = |set: Nbt| {
        let body = registry("minecraft:block_sound_set", &[("minecraft:stone", None), ("t:mine", Some(set))]);
        conn.registry_data(&mut Reader::new(&body), &mut out)
    };
    let unknown = compound(vec![("sound_id", text("t:unknown"))]);
    for set in [
        compound(vec![]),
        compound(vec![("volume", Nbt::Float(10.0)), ("pitch", Nbt::Float(2.0))]),
        compound(vec![("volume", Nbt::Float(1.0e-5)), ("pitch", Nbt::Float(1.0e-5)), ("hit_sound", unknown)]),
        compound(vec![("step_sound", text("block.wool.step"))]),
    ] {
        received(set.clone()).unwrap_or_else(|e| panic!("{set:?}: {e}"));
    }
    for set in [
        compound(vec![("volume", Nbt::Float(10.1))]),
        compound(vec![("volume", Nbt::Float(0.0))]),
        compound(vec![("volume", Nbt::Float(f32::NAN))]),
        compound(vec![("pitch", Nbt::Float(2.1))]),
        compound(vec![("pitch", text("1"))]),
        compound(vec![("break_sound", text("t:unknown"))]),
        compound(vec![("fall_sound", compound(vec![("sound_id", text("Not An Id"))]))]),
        text("minecraft:stone"),
    ] {
        let refused = received(set.clone());
        assert!(matches!(&refused, Err(Error::Registry(why)) if why.contains("t:mine")), "{set:?}: {refused:?}");
        let reason = crate::reason::from_error(&refused.unwrap_err(), Some("minecraft:registry_data"));
        assert!(matches!(crate::reason::parse(&reason), crate::reason::Reason::Key("disconnect.packetError")), "{reason}");
    }
}
