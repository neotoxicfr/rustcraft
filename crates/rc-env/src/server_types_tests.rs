//! Environment of a world whose types come from a server or a data pack instead of the game.

use super::*;
use rc_data::{Biome, DimensionType, Ease, EnvEntry};

const WORLD: &str = "t:world";

fn on(attr: &str) -> EnvEntry {
    EnvEntry { attr: attr.into(), op: EnvOp::Override, arg: [1.0, 0.0, 0.0, 0.0] }
}

/// The attributes and the timeline of a type are those received, found by the type's name and not
/// by the world's; the weather needs an open sky and a world that is not the End.
#[test]
fn the_types_received_shape_the_world() {
    let sky = DimensionType { name: "t:type".into(), has_skylight: true, ..Default::default() };
    let hot = DimensionType {
        name: "t:hot".into(),
        attributes: vec![on("gameplay/fast_lava"), on("gameplay/water_evaporates")],
        timelines: vec!["t:pulse".into()],
        ..Default::default()
    };
    let closed = DimensionType { name: "t:closed".into(), has_ceiling: true, ..sky.clone() };
    let keys = vec![(0, [0.0; 4]), (100, [1.0, 0.0, 0.0, 0.0])];
    let track = rc_data::Track { attr: "visual/star_brightness".into(), op: EnvOp::Override, ease: Ease::Linear, keys };
    let pulse = Timeline { name: "t:pulse".into(), clock: "t:clock".into(), period: 0, tracks: vec![track] };
    let types = WorldTypes {
        dimension_types: vec![sky, hot, closed],
        biomes: vec![
            Biome { name: "t:dry".into(), has_precipitation: false, ..Biome::unknown() },
            Biome {
                name: "t:hot".into(),
                attributes: vec![
                    on("gameplay/water_evaporates"),
                    EnvEntry { arg: [0.0; 4], ..on("gameplay/piglins_zombify") },
                ],
                ..Biome::unknown()
            },
        ],
        timelines: vec![pulse],
    };
    let biomes = ["t:dry".to_owned(), "t:hot".to_owned()];
    let env = |dimension_type: &str, world: &str| Env::new(&types, dimension_type, world, &biomes);

    let mut open = env("t:type", WORLD);
    assert_eq!((open.eval_global(Attr::FastLava)[0], open.eval_in_biome(Attr::WaterEvaporates, 0)[0]), (0.0, 0.0));
    assert!(open.has_weather() && !open.has_precipitation(0));
    let evaporates = |env: &Env| [0, 1, 9].map(|biome| env.rule_in_biome(Attr::WaterEvaporates, biome));
    assert_eq!(evaporates(&open), [false, true, false], "by the biome (absent: the dimension's)");
    assert_eq!(evaporates(&env("t:hot", WORLD)), [true; 3], "by the type");
    assert!(!env("t:type", "minecraft:the_end").has_weather(), "never in the End");
    assert!(!env("t:closed", WORLD).has_weather(), "closed by a ceiling");

    let zombify = |env: &Env| [0, 1, 9].map(|biome| env.rule_in_biome(Attr::PiglinsZombify, biome));
    assert_eq!(zombify(&open), [true, false, true], "by the biome (without a word of either: they do)");

    let mut hot = env("t:hot", WORLD);
    assert_eq!((hot.eval_global(Attr::FastLava)[0], hot.eval_in_biome(Attr::WaterEvaporates, 0)[0]), (1.0, 1.0));
    hot.clocks.set_time(0, &[("t:clock".into(), 50, 0.0, 1.0)]);
    assert_eq!(hot.eval_global(Attr::StarBrightness)[0], 0.5, "half way between the two keys");
}
