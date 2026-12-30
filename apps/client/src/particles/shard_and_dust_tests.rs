//! Which sprite the shards of an item take, which blocks give falling dust and fragments, and the
//! first frame of the falling dust, on the resources of the installed game.

use super::tests::{assets, engine};
use super::*;
use rc_packets::item::ItemStack;

struct Game {
    data: rc_data::VersionData,
    items: rc_assets::item::ItemModels,
    particles: ParticleAssets,
}

fn game() -> Option<Game> {
    let data = rc_testdata::version_data()?;
    let install = rc_testdata::need(rc_data::locate(rc_data::game::VERSION).ok(), "game installed")?;
    let assets = rc_testdata::need(
        rc_assets::Assets::for_install(&install.client_jar, &[], None).ok(),
        "resources of the game's jar",
    )?;
    let items = rc_assets::item::ItemModels::load(&assets, data.items.iter().map(|i| i.model.as_str()));
    let blocks = rc_assets::build(&assets, &data);
    let particles = ParticleAssets::load(&assets, &data, &blocks, &items);
    Some(Game { data, items, particles })
}

/// A stack whose components change its model breaks into bits of that model, not of its item's
/// default one; the blocks drawn by a block entity (chest, sign) give falling dust, those that
/// draw nothing do not; the light block gives fragments, the barrier and fire none.
#[test]
fn shards_and_dust_follow_the_model_of_the_game() {
    let Some(Game { data, items, particles: a }) = game() else { return };
    let part = |name: &str| {
        let b = data.blocks.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("{name}"));
        *a.block(b.default_state).expect("a part")
    };
    for name in ["minecraft:chest", "minecraft:oak_sign", "minecraft:white_banner", "minecraft:skeleton_skull"] {
        assert!(!part(name).invisible, "{name} gives falling dust");
    }
    for name in ["minecraft:barrier", "minecraft:light", "minecraft:structure_void", "minecraft:moving_piston"] {
        assert!(part(name).invisible, "{name} gives none");
    }
    assert!(!part("minecraft:light").none);
    // Those of `/particle block` only: a broken light block has no box to break into fragments.
    let light = data.blocks.iter().find(|b| b.name == "minecraft:light").expect("light").default_state;
    assert!(data.shape(data.state(light).expect("light").outline).is_empty());
    assert!(part("minecraft:barrier").none && part("minecraft:structure_void").none);
    // Since 26.4.1 fire breaks like any block, with its sound, and still shows no piece.
    assert!(part("minecraft:fire").none && part("minecraft:soul_fire").none && !part("minecraft:campfire").none);

    let id = |registry: &str, name: &str| {
        let names = &data.registry(registry).expect("registry").entries;
        names.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name}"))
    };
    let (diamond, stick) = (id("minecraft:item", "minecraft:diamond"), id("minecraft:item", "minecraft:stick"));
    let (of_diamond, of_stick) = (a.items[diamond].clone(), a.items[stick].clone());
    assert!(of_stick.len() == 1 && of_stick[0] != 0 && of_stick != of_diamond, "{of_stick:?} {of_diamond:?}");
    let ids = crate::stack::ComponentIds::new(&data);
    let look = ItemLook { models: Some(&items), data: &data, ids: &ids };
    let mut p = Particles::new(a, &data);
    let plain = ItemStack { item: diamond as i32, count: 1, added: Vec::new(), removed: Vec::new() };
    assert_eq!(p.item_sprites(&plain, &look), diamond as i32);
    let mut model = vec![b"minecraft:stick".len() as u8];
    model.extend(b"minecraft:stick");
    let component = id("minecraft:data_component_type", "minecraft:item_model") as u16;
    let modelled = ItemStack { added: vec![(component, model.into())], ..plain };
    let shards = p.item_sprites(&modelled, &look);
    assert_eq!(p.assets.items[shards as usize], of_stick);
    let known = p.assets.items.len();
    assert_eq!((p.item_sprites(&modelled, &look), p.assets.items.len()), (shards, known), "kept once");
}

/// Falling dust: the roll of the tick before its birth is zero, so its first frames sweep from
/// upright to the roll drawn.
#[test]
fn falling_dust_first_sweeps_from_zero() {
    let a = assets();
    let m = Make { a: &a, terrain: &[], dust: &[], scope: None };
    let mut spell = Rng(1);
    let o = Options { state: 1, ..Default::default() };
    let q = create(K::FallingDust, &o, [0.0; 3], [0.0; 3], Rng(2), &mut spell, &m).expect("dust");
    assert!(q.roll > 0.0);
    assert_eq!(q.old_roll, 0.0);
}

/// A vibration signal is drawn whatever the distance and the particle setting.
#[test]
fn vibration_is_forced() {
    let mut p = engine(&rc_data::VersionData::default());
    p.level = 2;
    let vib = Some((rc_packets::entity::VibDest::Block([100, 0, 0]), 20));
    assert!(p.spawn(K::Vibration, &Options { vib, ..Default::default() }, [100.0, 0.0, 0.0], [0.0; 3]));
}
