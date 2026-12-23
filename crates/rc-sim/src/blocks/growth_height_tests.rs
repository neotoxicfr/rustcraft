//! Bone meal near the top of the world and on grass: heights and flowers read where the game's
//! files hold them. Fresh flat world of `g6f01_tests` (the 26.3 cache and the client jar are
//! required), whose last layer is y = 319.

use crate::blocks::P;
use crate::blocks::g6f01_tests::{W, world};

/// Whether `plant` standing on `ground` at height `y` takes bone meal.
fn takes_bone_meal(w: &mut W, plant: &str, ground: &str, y: i32) -> bool {
    let at: P = [5, y, 5];
    w.p.run(&format!("fill 0 300 0 15 319 15 minecraft:air\nsetblock 5 {} 5 {ground}\n", y - 1));
    w.set(at, plant);
    assert!(w.name(at).starts_with(plant.split('[').next().unwrap_or(plant)), "{plant} at {y}: {}", w.name(at));
    w.p.s.grow_with_bone_meal(at)
}

/// The lowest trunk, or the cap's radius, has to fit under the top of the world; otherwise the
/// bone meal stays in the hand. The propagule alone does not look. Fails on the code before: the
/// sizes, looked for in the wrong place of the files, counted as 0 (2 for the caps).
#[test]
fn a_tree_too_tall_for_the_world_takes_no_bone_meal() {
    let mut w = world("m23-height");
    let dirt = "minecraft:dirt";
    let mycelium = "minecraft:mycelium";
    for (plant, ground, highest) in [
        ("minecraft:oak_sapling", dirt, 315),
        ("minecraft:azalea", dirt, 313),
        ("minecraft:brown_mushroom", mycelium, 312),
        ("minecraft:red_mushroom", mycelium, 313),
    ] {
        assert!(!takes_bone_meal(&mut w, plant, ground, highest + 1), "{plant} at {}", highest + 1);
        assert!(takes_bone_meal(&mut w, plant, ground, highest), "{plant} at {highest}");
    }
    let propagule = "minecraft:mangrove_propagule[hanging=false]";
    assert!(takes_bone_meal(&mut w, propagule, dirt, 319), "propagule on the last layer");
}

/// A mushroom whose giant form a data pack replaced by something else takes no bone meal.
#[test]
fn a_mushroom_without_its_giant_form_takes_no_bone_meal() {
    let mut w = world("m23-no-giant");
    let (plant, ground) = ("minecraft:brown_mushroom", "minecraft:mycelium");
    assert!(takes_bone_meal(&mut w, plant, ground, 305));
    w.p.s.life.pack.insert_test_file("worldgen/feature/huge_brown_mushroom", r#"{"type":"minecraft:no_op"}"#);
    assert!(!takes_bone_meal(&mut w, plant, ground, 305));
}

/// The flowers of a biome are found through every kind of selector, in the order of the files, the
/// default of a random selector last. Fails on the code before: nothing below a selector was found.
#[test]
fn flowers_are_found_below_the_selectors_of_the_biome() {
    let mut w = world("m23-flowers");
    for (file, json) in [
        ("biome/plains", r#"{"features":[["minecraft:m23_choice"],[]]}"#),
        ("placed_feature/m23_choice", r#"{"feature":"minecraft:m23_choice","placement":[]}"#),
        (
            "feature/m23_choice",
            r#"{"type":"minecraft:random_selector","default":"minecraft:m23_coin",
                "features":[{"chance":0.5,"feature":{"feature":"minecraft:flower_plain","placement":[]}}]}"#,
        ),
        ("placed_feature/m23_coin", r#"{"feature":"minecraft:m23_coin","placement":[]}"#),
        (
            "feature/m23_coin",
            r#"{"type":"minecraft:random_boolean_selector","feature_true":"minecraft:m23_weights",
                "feature_false":{"feature":"minecraft:flower_meadow","placement":[]}}"#,
        ),
        (
            "placed_feature/m23_weights",
            r#"{"feature":{"type":"minecraft:weighted_random_selector",
                "features":[{"weight":1,"data":{"feature":"minecraft:flower_swamp","placement":[]}}]},"placement":[]}"#,
        ),
    ] {
        w.p.s.life.pack.insert_test_file(&format!("worldgen/{file}"), json);
    }
    let flowers = w.p.s.biome_bone_meal_features([5, -61, 5]);
    assert_eq!(flowers, ["minecraft:flower_plain", "minecraft:flower_swamp", "minecraft:flower_meadow"]);
}

/// A list of placed features written as a tag is followed, for a step of the biome as for a
/// selector, in the order of the tag. Fails on the code before: nothing was found.
#[test]
fn flowers_are_found_through_the_tags_of_placed_features() {
    let mut w = world("m23-flower-tags");
    for (file, json) in [
        ("worldgen/biome/plains", r##"{"features":["#minecraft:m23_step"]}"##),
        ("tags/worldgen/placed_feature/m23_step", r#"{"values":["minecraft:m23_meadow","minecraft:m23_choice"]}"#),
        ("worldgen/placed_feature/m23_meadow", r#"{"feature":"minecraft:flower_meadow","placement":[]}"#),
        (
            "worldgen/placed_feature/m23_choice",
            r##"{"feature":{"type":"minecraft:simple_random_selector","features":"#minecraft:m23_list"},"placement":[]}"##,
        ),
        ("tags/worldgen/placed_feature/m23_list", r#"{"values":["minecraft:m23_plain"]}"#),
        ("worldgen/placed_feature/m23_plain", r#"{"feature":"minecraft:flower_plain","placement":[]}"#),
    ] {
        w.p.s.life.pack.insert_test_file(file, json);
    }
    let flowers = w.p.s.biome_bone_meal_features([5, -61, 5]);
    assert_eq!(flowers, ["minecraft:flower_meadow", "minecraft:flower_plain"]);
}

/// A selector's list of one placed feature, written in place without brackets, is read. Fails on the
/// code before: ignored.
#[test]
fn a_selector_of_one_feature_without_brackets_is_followed() {
    let mut w = world("m23-flower-inline");
    let pack = &mut w.p.s.life.pack;
    pack.insert_test_file("worldgen/biome/plains", r#"{"features":[["minecraft:m23_one"]]}"#);
    let one = r#"{"feature":{"type":"minecraft:simple_random_selector",
        "features":{"feature":"minecraft:flower_plain","placement":[]}},"placement":[]}"#;
    pack.insert_test_file("worldgen/placed_feature/m23_one", one);
    assert_eq!(w.p.s.biome_bone_meal_features([5, -61, 5]), ["minecraft:flower_plain"]);
}

/// Selectors nested through tags are followed as deep as those written in place. Fails on the code
/// before: a tag counted as a level, the search stopped twice as early.
#[test]
fn tags_of_placed_features_are_no_nesting_level() {
    let mut w = world("m23-flower-depth");
    let pack = &mut w.p.s.life.pack;
    pack.insert_test_file("worldgen/biome/plains", r##"{"features":[["minecraft:m23_0"]]}"##);
    for i in 0..6 {
        let choice = format!(
            r##"{{"feature":{{"type":"minecraft:simple_random_selector","features":"#minecraft:m23_{i}"}},"placement":[]}}"##
        );
        pack.insert_test_file(&format!("worldgen/placed_feature/m23_{i}"), &choice);
        let next = format!(r#"{{"values":["minecraft:m23_{}"]}}"#, i + 1);
        pack.insert_test_file(&format!("tags/worldgen/placed_feature/m23_{i}"), &next);
    }
    pack.insert_test_file("worldgen/placed_feature/m23_6", r#"{"feature":"minecraft:flower_plain","placement":[]}"#);
    assert_eq!(w.p.s.biome_bone_meal_features([5, -61, 5]), ["minecraft:flower_plain"]);
}
