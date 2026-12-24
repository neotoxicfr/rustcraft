//! Enchantment effects of a data pack: identifiers without their namespace, an empty list of
//! charging sounds, conditions of the effects on a spawned projectile. Fresh flat world: the 26.3
//! data cache and the client jar are required (absent: FAILURE).

use rc_proto::nbt::Nbt;
use serde_json::json;

use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};
use crate::tests_g3f13::{finish, open, reopen};

const PACK_META: &str = r#"{"pack":{"description":"enchantment tests","min_format":121,"max_format":121}}"#;

/// Definition of a pack enchantment with these `effects`, for any level and slot.
fn definition(effects: &serde_json::Value) -> String {
    json!({
        "description": "test", "supported_items": "#minecraft:enchantable/bow", "weight": 1, "max_level": 3,
        "min_cost": {"base": 1, "per_level_above_first": 0}, "max_cost": {"base": 2, "per_level_above_first": 0},
        "anvil_cost": 1, "slots": ["any"], "effects": effects
    })
    .to_string()
}

/// Flat world opened with the enchantments `p:<name>` of a data pack.
fn open_with(tag: &str, enchantments: &[(&str, serde_json::Value)]) -> (Probe, std::path::PathBuf) {
    let (p, dir) = open(tag);
    let data = p.s.data.clone();
    drop(p);
    let pack = dir.join("datapacks").join("p");
    let folder = pack.join("data").join("p").join("enchantment");
    std::fs::create_dir_all(&folder).expect("pack folder");
    std::fs::write(pack.join("pack.mcmeta"), PACK_META).expect("pack.mcmeta");
    for (name, effects) in enchantments {
        std::fs::write(folder.join(format!("{name}.json")), definition(effects)).expect("enchantment file");
    }
    let p = reopen(&dir, data);
    for (name, _) in enchantments {
        assert!(p.s.life.pack.get("enchantment", &format!("p:{name}")).is_some(), "p:{name} not read");
    }
    (p, dir)
}

/// One `id` carrying `enchantments` (identifier, level).
fn enchanted(id: &str, enchantments: &[(&str, i32)]) -> Stack {
    let mut s = Stack { id: id.into(), count: 1, components: None };
    let levels = enchantments.iter().map(|(e, l)| ((*e).to_owned(), Nbt::Int(*l))).collect();
    crate::items::set_component(&mut s, "minecraft:enchantments", Nbt::Compound(levels));
    s
}

/// A predicate naming `zombie` means `minecraft:zombie`, alone or in a list, for the entity type
/// and for the item; another namespace stays another identifier.
#[test]
fn predicates_complete_the_default_namespace() {
    let (p, dir) = open("ench-namespace");
    let zombie =
        |ty: serde_json::Value| p.s.entity_matches(Some("minecraft:zombie"), &json!({"minecraft:entity_type": ty}));
    assert!(zombie(json!("minecraft:zombie")) && zombie(json!("zombie")));
    assert!(zombie(json!(["pig", "zombie"])) && zombie(json!(["minecraft:zombie"])));
    assert!(!zombie(json!("pig")) && !zombie(json!("p:zombie")) && !zombie(json!(["p:zombie", "pig"])));
    assert!(zombie(json!("#minecraft:undead")) && !zombie(json!("#minecraft:arthropod")));
    let bow = Stack { id: "minecraft:bow".into(), count: 1, components: None };
    let bow = |items: serde_json::Value| p.s.ench_item_matches(Some(&bow), &json!({"items": items}));
    assert!(bow(json!("bow")) && bow(json!(["trident", "bow"])) && bow(json!("minecraft:bow")));
    assert!(!bow(json!("p:bow")) && !bow(json!(["trident"])));
    finish(p, dir);
}

/// An empty list of charging sounds gives none (before: a panic of the server thread) and lets
/// another enchantment of a lower level give its own.
#[test]
fn an_empty_list_of_charging_sounds_gives_none() {
    const SOUNDS: &str = "minecraft:crossbow_charging_sounds";
    let (p, dir) = open_with("ench-sounds", &[("silent", json!({SOUNDS: []}))]);
    assert_eq!(p.s.ench_highest(&enchanted("minecraft:crossbow", &[("p:silent", 3)]), SOUNDS), None);
    let both = enchanted("minecraft:crossbow", &[("p:silent", 3), ("minecraft:quick_charge", 2)]);
    let sounds = p.s.ench_highest(&both, SOUNDS).expect("sounds of Quick Charge");
    assert_eq!(sounds["start"], "minecraft:item.crossbow.quick_charge_2");
    finish(p, dir);
}

/// Fire ticks of a projectile of `kind` just shot by `weapon`.
fn fire_when_shot(p: &mut Probe, kind: PKind, weapon: &Stack) -> i32 {
    let ammo = Stack { id: "minecraft:arrow".into(), count: 1, components: None };
    let mut shot = Proj::new(kind, p.s.proj_new_id(), [0.5, -50.0, 0.5], ammo.clone());
    shot.weapon = Some(weapon.clone());
    p.s.proj_spawn(shot, &ammo);
    p.s.proj.list.last().expect("projectile").fire
}

/// The `ignite` effect on a spawned projectile only applies when its requirements hold, read with
/// the projectile as the entity. Before: the requirements were not read, every shot burned.
#[test]
fn a_projectile_burns_only_when_the_requirements_hold() {
    let ignite = |requirements: serde_json::Value| {
        json!({"minecraft:projectile_spawned": [
            {"requirements": requirements, "effect": {"type": "minecraft:ignite", "duration": 5.0}}
        ]})
    };
    let of_type = |ty: &str| json!({"type": "minecraft:entity_properties", "entity": "this", "predicate": {"minecraft:entity_type": ty}});
    let (mut p, dir) = open_with(
        "ench-ignite",
        &[
            ("rain_fire", ignite(json!({"type": "minecraft:weather_check", "raining": true}))),
            ("arrow_fire", ignite(of_type("minecraft:arrow"))),
        ],
    );
    let bow = |e: &str| enchanted("minecraft:bow", &[(e, 1)]);
    // The rain that falls counts, not the one that is only announced.
    (p.s.life.weather.raining, p.s.life.weather.rain_level) = (true, 0.0);
    assert_eq!(fire_when_shot(&mut p, PKind::Arrow, &bow("p:rain_fire")), 0, "dry weather");
    p.s.life.weather.rain_level = 1.0;
    assert_eq!(fire_when_shot(&mut p, PKind::Arrow, &bow("p:rain_fire")), 100, "rain");
    assert_eq!(fire_when_shot(&mut p, PKind::Arrow, &bow("p:arrow_fire")), 100, "an arrow");
    assert_eq!(fire_when_shot(&mut p, PKind::SpectralArrow, &bow("p:arrow_fire")), 0, "a spectral arrow");
    assert_eq!(fire_when_shot(&mut p, PKind::Arrow, &bow("minecraft:flame")), 2000, "Flame, no requirement");
    finish(p, dir);
}
