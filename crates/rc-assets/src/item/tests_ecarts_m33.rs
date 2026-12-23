//! Chest model of a pack's item definition: any texture of the resources, lid opening, half of a
//! double chest. Definitions and textures written here (no game data).

use super::tests_g2f04::{T, V};
use super::*;

const PNG: &[u8] = b"not read here";

/// Data of the chest layer of `model`, among packs that hold three chest textures.
fn chest(model: &str) -> Vec<u32> {
    let definition = format!(r#"{{"model":{{"type":"special","base":"item/chest","model":{model}}}}}"#);
    let files: [(&str, &[u8]); 4] = [
        ("assets/minecraft/items/chest.json", definition.as_bytes()),
        ("assets/pack/textures/entity/chest/gold.png", PNG),
        ("assets/pack/textures/entity/chest/old/oak.png", PNG),
        ("assets/minecraft/textures/entity/chest/normal.png", PNG),
    ];
    let dir = crate::source::testkit::dir("m33-chest", &files);
    let assets = Assets::new(vec![crate::source::Source::dir(&dir)]);
    let models = ItemModels::load(&assets, ["minecraft:chest"]);
    let (mut layers, mut key) = (Vec::new(), Vec::new());
    let (stack, env) = (T::default(), V::default());
    models.layers("minecraft:chest", "minecraft:chest", &stack, &env, 0, &mut layers, &mut key);
    let _ = std::fs::remove_dir_all(dir);
    layers[0].tints.to_vec()
}

#[test]
fn chest_model_keeps_its_texture_its_lid_and_its_half() {
    let game = CHEST_TEXTURES.len() as u32;
    assert_eq!(chest(r#"{"type":"chest","texture":"normal"}"#), [0]);
    // The textures of the packs follow those of the game, in alphabetical order.
    assert_eq!(chest(r#"{"type":"chest","texture":"pack:gold"}"#), [game]);
    assert_eq!(chest(r#"{"type":"chest","texture":"pack:old/oak"}"#), [game + 1]);
    assert_eq!(chest(r#"{"type":"chest","texture":"pack:absent"}"#), [u32::MAX]);
    let open = 0.5f32.to_bits();
    assert_eq!(chest(r#"{"type":"chest","texture":"normal","openness":0.5}"#), [0, open, 0]);
    assert_eq!(chest(r#"{"type":"chest","texture":"normal","chest_type":"left"}"#), [0, 0, 1]);
    assert_eq!(chest(r#"{"type":"chest","texture":"normal","openness":0.5,"chest_type":"right"}"#), [0, open, 2]);
}
