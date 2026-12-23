//! Narrator: rows of the layers of a flat world. Needs the installed game and a GPU, skipped without them.

use super::*;
use crate::tests_ecarts_m41::{Ears, KEYBOARD, Stage};

/// A layer whose block has no item (air, the only one of "The Void") is read as its rank alone.
#[test]
fn a_layer_without_an_item_says_only_its_rank() {
    let Some(s) = Stage::new() else { return };
    let data = Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
    let presets = rc_sim::storage::creation_data(&data).expect("creation data").flat_presets;
    let void = presets.into_iter().find(|p| p.id.ends_with("the_void")).expect("official preset").settings;
    let blocks: Vec<String> = layers(&void).into_iter().map(|l| l.0).collect();
    assert_eq!(blocks, ["minecraft:air"]);

    let height = s.t("createWorld.customize.flat.height");
    let hear = |flat: &Nbt| {
        let mut f = FlatEdit::new(flat.clone());
        f.icons = Some(ItemIcons::new(data.clone()));
        f.layout(&s.gui);
        let l = f.panel.list.as_mut().expect("list of the layers");
        (l.selected, l.focused) = (Some(0), true);
        Ears::new().hear(&s.gui.lang, KEYBOARD, |out| f.narrate(&s.gui, out))
    };
    let rank = s.with("narrator.position.list", &["2", "2"]);
    let heard = hear(&void);
    assert!(heard.contains(&rank) && !heard.contains(&height), "{heard}");
    assert!(!heard.contains(&s.t("block.minecraft.air")), "{heard}");
    for (block, name) in [
        ("minecraft:dirt", "block.minecraft.dirt"),
        ("minecraft:water", "item.minecraft.water_bucket"),
        ("minecraft:lava", "item.minecraft.lava_bucket"),
        ("minecraft:redstone_wire", "item.minecraft.redstone"),
        ("minecraft:cauldron", "block.minecraft.cauldron"),
        ("minecraft:water_cauldron", "block.minecraft.cauldron"),
        ("minecraft:lava_cauldron", "block.minecraft.cauldron"),
        ("minecraft:powder_snow_cauldron", "block.minecraft.cauldron"),
        ("minecraft:big_dripleaf_stem", "block.minecraft.big_dripleaf"),
    ] {
        let mut flat = void.clone();
        set_layers(&mut flat, &[(block.into(), 3)]);
        let said = format!("{}. {height}. 3", s.with("narrator.select", &[&s.t(name)]));
        let heard = hear(&flat);
        assert!(heard.contains(&rank) && heard.contains(&said), "{said}\n{heard}");
    }
}
