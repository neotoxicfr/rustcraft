//! Combat, enchantments of a data pack: the blow and its knockback, the wear of an item, the
//! crossbow of a creature. Fresh flat world; the 26.3 data cache and the client jar are required
//! (absent: FAILURE).

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto_v777::play::SoundRef;
use serde_json::{Value, json};

use crate::blocks::probe::Probe;
use crate::minecart::{CKind, Cart};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, open_world};
use crate::player::Stack;

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;

/// The player in the middle of a flat world whose data pack holds the enchantments `test:<name>`,
/// with these effects, in any slot, and these other files.
fn world(tag: &str, enchantments: &[(&str, Value)], files: &[(&str, &str)]) -> Probe {
    let (p, dir) = new_world(tag);
    drop(p);
    let pack = dir.join("datapacks").join("test");
    let write = |path: &str, text: &str| {
        let file = pack.join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("pack folder");
        std::fs::write(file, text).expect("pack file");
    };
    write("pack.mcmeta", r#"{"pack":{"description":"test","min_format":121,"max_format":121}}"#);
    for (name, effects) in enchantments {
        let definition = json!({
            "description": "test", "supported_items": "#minecraft:enchantable/durability", "weight": 1, "max_level": 3,
            "min_cost": {"base": 1, "per_level_above_first": 0}, "max_cost": {"base": 2, "per_level_above_first": 0},
            "anvil_cost": 1, "slots": ["any"], "effects": effects
        });
        write(&format!("data/test/enchantment/{name}.json"), &definition.to_string());
    }
    for (path, text) in files {
        write(path, text);
    }
    let mut p = open_world(&dir);
    for (name, _) in enchantments {
        assert!(p.s.life.pack.get("enchantment", &format!("test:{name}")).is_some(), "setup: test:{name} not read");
    }
    p.s.pos = [0.5, G, 0.5];
    p.s.yaw = 0.0;
    p.s.on_ground = true;
    p.s.life.vit.health = 20.0;
    p
}

fn enchanted(id: &str, enchantment: &str, level: i32) -> Stack {
    let mut s = Stack { id: id.into(), count: 1, components: None };
    let levels = std::iter::once((enchantment.to_owned(), Nbt::Int(level))).collect();
    crate::items::set_component(&mut s, "minecraft:enchantments", Nbt::Compound(levels));
    s
}

/// The player holds `item`, its attack fully charged.
fn arm(p: &mut Probe, item: Stack) {
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(item);
    p.s.equipment_tick();
    p.s.mobs.attack_ticker = 100;
    p.s.life.vit.sprinting = false;
}

/// A creature with a lot of health and none of its random strengths, without any thought.
fn sturdy(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> Mob {
    let mut m = p.s.new_mob(kind, pos, 180.0);
    m.attrs.max_health.base = 500.0;
    m.attrs.knockback_resistance.base = 0.0;
    m.health = 500.0;
    m.no_ai = true;
    m
}

/// `damage` +3, only against a pig; `knockback` +2 against anything.
fn heavy() -> Value {
    json!({
        "minecraft:damage": [{
            "effect": {"type": "minecraft:add", "value": 3.0},
            "requirements": {"type": "minecraft:entity_properties", "entity": "this", "predicate": {"minecraft:entity_type": "minecraft:pig"}}
        }],
        "minecraft:knockback": [{"effect": {"type": "minecraft:add", "value": 2.0}}]
    })
}

/// The damage and the knockback a pack enchantment adds to the item in hand count in the blow of the
/// player and of a creature, against the victims its conditions name. Fails on the code before: only
/// the enchantments of the game counted, by their name.
#[test]
fn a_pack_enchantment_strengthens_a_blow() {
    let mut p = world("m12-heavy", &[("heavy", heavy())], &[]);
    let stick = enchanted("minecraft:stick", "test:heavy", 1);
    let bare = |p: &mut Probe, kind| {
        let mut m = sturdy(p, kind, [0.5, G, 2.0]);
        m.on_ground = false;
        arm(p, Stack { id: "minecraft:stick".into(), count: 1, components: None });
        p.s.player_attack_mob(&mut m);
        (500.0 - m.health, m.vel[2])
    };
    let plain = bare(&mut p, Kind::Pig);
    assert_eq!(plain.0, 1.0, "setup: a plain stick");
    for (kind, damage) in [(Kind::Pig, 4.0), (Kind::Cow, 1.0)] {
        let mut m = sturdy(&mut p, kind, [0.5, G, 2.0]);
        m.on_ground = false;
        arm(&mut p, stick.clone());
        p.s.player_attack_mob(&mut m);
        assert_eq!(500.0 - m.health, damage, "{kind:?}");
        // Half of the default push, then the enchantment's: 2 / 2.
        assert!((m.vel[2] - (plain.1 / 2.0 + 1.0)).abs() < 1e-6, "{kind:?}: {} after {}", m.vel[2], plain.1);
    }
    // A minecart is pushed too, and is no pig.
    let id = p.s.proj_new_id();
    p.s.cart_add(Cart::new(CKind::Rideable, id, [0.5, G, 2.0]));
    arm(&mut p, stick.clone());
    assert!(p.s.cart_attacked(id));
    let c = p.s.carts.list.iter().flatten().find(|c| c.id == id).expect("minecart");
    assert!((c.vel[2] - 1.0).abs() < 1e-6, "minecart: {:?}", c.vel);
    // The blow of a creature on another.
    let hit = |p: &mut Probe, weapon: Option<Stack>| {
        let pig = sturdy(p, Kind::Pig, [4.5, G, 2.0]);
        let id = pig.id;
        p.s.add_mob(pig);
        let mut zombie = sturdy(p, Kind::Zombie, [4.5, G, 0.5]);
        zombie.yaw = 0.0;
        zombie.equipment[0] = weapon;
        assert!(p.s.mob_attack(&mut zombie, Ent::Mob(id)));
        let pig = p.s.mob_ref(id).expect("pig");
        (500.0 - pig.health, pig.vel[2])
    };
    let (without, with) = (hit(&mut p, None), hit(&mut p, Some(stick)));
    assert_eq!(with.0, without.0 + 3.0, "blow of a zombie");
    assert!(with.1 > without.1 + 0.5, "push of a zombie: {} then {}", without.1, with.1);
}

/// The wear of an item follows the `item_damage` effects of all its enchantments and their
/// conditions on the item. Fails on the code before: only Unbreaking counted, by its name.
#[test]
fn a_pack_enchantment_changes_the_wear() {
    let on = |item: &str, value: Value| {
        json!({"minecraft:item_damage": [{
            "effect": value,
            "requirements": {"type": "minecraft:match_tool", "predicate": {"items": item}}
        }]})
    };
    let set = json!({"type": "minecraft:set", "value": 0.0});
    let add = json!({"type": "minecraft:add", "value": 2.0});
    let mut p = world("m12-wear", &[("eternal", on("minecraft:iron_sword", set)), ("fragile", on("minecraft:bow", add))], &[]);
    let mut wear = |s: Stack| {
        let slot = 36 + p.s.held as usize;
        p.s.slots[slot] = Some(s);
        p.s.hurt_item(slot, 1);
        p.s.life.items.damage(p.s.slots[slot].as_ref().expect("item"))
    };
    let worn = [
        ("minecraft:iron_sword", "test:eternal", 0),
        ("minecraft:bow", "test:eternal", 1),
        ("minecraft:bow", "test:fragile", 3),
        ("minecraft:iron_sword", "test:fragile", 1),
    ];
    for (item, enchantment, expected) in worn {
        assert_eq!(wear(enchanted(item, enchantment, 1)), expected, "{item} with {enchantment}");
    }
    // Unbreaking spares some of twenty points.
    assert!((0..20).map(|_| wear(enchanted("minecraft:iron_sword", "minecraft:unbreaking", 3))).sum::<i32>() < 20);
}

/// A creature's crossbow with Quick Charge loads with the sounds of its enchantment, which has none
/// for the middle. Fails on the code before: the sounds of a plain crossbow.
#[test]
fn a_creatures_quick_crossbow_has_its_sounds() {
    let mut p = world("m12-crossbow", &[], &[]);
    let sound = |p: &Probe, name: &str| p.s.data.registry_id("minecraft:sound_event", name).expect("sound") as i32;
    let known = ["loading_start", "loading_middle", "loading_end", "quick_charge_2"];
    let ids = known.map(|s| sound(&p, &format!("minecraft:item.crossbow.{s}")));
    let mut heard = |level: i32| {
        let mut m = sturdy(&mut p, Kind::Pillager, [0.5, G, 4.0]);
        m.equipment[0] = Some(match level {
            0 => Stack { id: "minecraft:crossbow".into(), count: 1, components: None },
            _ => enchanted("minecraft:crossbow", "minecraft:quick_charge", level),
        });
        let _ = p.take_events();
        let ticks = p.s.crossbow_charge_duration(&m);
        for t in 0..=ticks {
            m.use_ticks = t;
            p.s.crossbow_use_tick(&mut m);
        }
        let played: Vec<&str> = p
            .take_events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Sound(s) => match s.sound {
                    SoundRef::Named(name) => panic!("{name} sent by its name"),
                    SoundRef::Id(id) => ids.iter().position(|&i| i == id).map(|k| known[k]),
                },
                _ => None,
            })
            .collect();
        (ticks, played)
    };
    assert_eq!(heard(0), (25, vec!["loading_start", "loading_middle", "loading_end"]));
    assert_eq!(heard(2), (15, vec!["quick_charge_2", "loading_end"]));
}
