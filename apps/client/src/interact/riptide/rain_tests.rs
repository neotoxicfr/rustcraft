//! Rain that lets a riptide trident carry its holder: the worlds that have it, the blocks it reaches.

use super::rained_on;
use rc_env::Env;

const FEET: [f64; 3] = [-0.5, 70.2, 3.9];
const TOP: f64 = 72.0;

/// The rain wets the player in a world with a sky and no ceiling, whatever the end of its name;
/// a server announcing rain under a ceiling, or in the End, wets nobody.
#[test]
fn rain_wets_the_player_where_the_world_has_weather() {
    let Some(mut d) = rc_testdata::version_data() else { return };
    let nether = d.dimension_types.iter_mut().find(|t| t.name == "minecraft:the_nether").expect("nether");
    assert!(nether.has_ceiling);
    nether.has_skylight = true;
    let wet = |dimension: &str, world: &str, rain: f32| {
        let mut env = Env::new(&d.world_types(), dimension, world, &[]);
        env.weather.rain = rain;
        rained_on(&env, FEET, TOP, |_| true)
    };
    assert!(wet("minecraft:overworld", "minecraft:overworld", 1.0));
    assert!(!wet("minecraft:overworld", "minecraft:overworld", 0.2), "the rain is only starting");
    assert!(wet("minecraft:overworld", "pack:the_end", 1.0), "a pack's world that only sounds like the End");
    assert!(!wet("minecraft:the_nether", "pack:cave", 1.0), "a sky, but a ceiling");
    assert!(!wet("minecraft:the_end", "minecraft:the_end", 1.0));
}

/// Either the block of the feet or that of the top of the box is enough, and no other is asked.
#[test]
fn rain_wets_the_feet_or_the_top_of_the_box() {
    let Some(d) = rc_testdata::version_data() else { return };
    let mut env = Env::new(&d.world_types(), "minecraft:overworld", "minecraft:overworld", &[]);
    env.weather.rain = 1.0;
    let reached = |block: [i32; 3]| rained_on(&env, FEET, TOP, |p| p == block);
    assert!(reached([-1, 70, 3]) && reached([-1, 72, 3]));
    assert!(!reached([-1, 71, 3]) && !reached([0, 70, 3]));
}
