//! Biome colours of a server: a biome it sends under a name of the game keeps its own colours.

use rc_assets::texture::Colormaps;
use rc_data::{Biome, WorldTypes};

#[test]
fn a_biome_sent_by_the_server_has_its_own_colours() {
    let maps = Colormaps { grass: None, foliage: None, dry_foliage: None };
    let red = Biome {
        name: "minecraft:plains".into(),
        grass_color: Some(0xff_0000),
        foliage_color: Some(0x00_ff00),
        dry_foliage_color: Some(0x11_2233),
        water_color: 0x00_00ff,
        ..Biome::unknown()
    };
    let types = WorldTypes { biomes: vec![red], ..Default::default() };
    let names = ["minecraft:plains".to_owned(), "minecraft:absent".to_owned()];
    let palette = rc_mesh::blocks::biome_palette(&types, &maps, &names);
    assert_eq!(palette[0], [0xff_0000, 0x00_ff00, 0x11_2233, 0x00_00ff]);
    assert_ne!(palette[1], palette[0], "a biome nobody described keeps the default ones");
}
