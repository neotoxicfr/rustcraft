//! Which worlds have weather, and what the rain of the others does: nothing.

use super::*;

fn dimension_type(d: &rc_data::VersionData, name: &str) -> DimensionType {
    d.dimension_types.iter().find(|t| t.name == name).cloned().expect(name)
}

/// A sky, no ceiling, and not the End: the End is told by the world's name, not by its type. A
/// data pack's world of the End's type rains; a world with a ceiling does not, sky or not.
#[test]
fn weather_follows_the_type_and_the_name_of_the_world() {
    let Some(d) = rc_testdata::version_data() else { return };
    let [surface, nether, end] =
        ["overworld", "the_nether", "the_end"].map(|n| dimension_type(&d, &format!("minecraft:{n}")));
    assert!(has_weather(Some(&surface), "minecraft:overworld"));
    assert!(has_weather(Some(&surface), "pack:island"));
    assert!(!has_weather(Some(&nether), "minecraft:the_nether"));
    assert!(!has_weather(Some(&end), "minecraft:the_end"));
    assert!(!has_weather(Some(&surface), "minecraft:the_end"));
    let ceiling = DimensionType { has_ceiling: true, ..surface.clone() };
    assert!(!has_weather(Some(&ceiling), "pack:cave"));
    let open_end = DimensionType { has_skylight: true, has_ceiling: false, ..end };
    assert!(has_weather(Some(&open_end), "pack:sky"));
}

/// Rain announced by the server in a world without weather: neither rain nor thunder there (rain
/// puts out fires, opens cauldrons, quickens the fishing).
#[test]
fn it_does_not_rain_in_a_world_without_weather() {
    let Some(d) = rc_testdata::version_data() else { return };
    let storm = |dimension: &str, world: &str| {
        let mut env = Env::new(&d.world_types(), dimension, world, &[]);
        env.weather.rain = 1.0;
        env.weather.thunder_raw = 1.0;
        (env.raining(), env.thundering())
    };
    assert_eq!(storm("minecraft:overworld", "minecraft:overworld"), (true, true));
    assert_eq!(storm("minecraft:the_nether", "minecraft:the_nether"), (false, false));
    assert_eq!(storm("minecraft:the_end", "minecraft:the_end"), (false, false));
}
