//! Combat, enchantments of a data pack: the blow and its knockback, the wear of an item, the
//! crossbow of a creature, the effects on the world, on the struck block and where the wearer
//! stands. Fresh flat world; the 26.3 data cache and the client jar are required (absent: FAILURE).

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
use crate::projectiles::physics::{BlockHit, EntityHit, Target};
use crate::projectiles::{PKind, Proj};

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;

/// The player in the middle of a flat world whose data pack holds the enchantments `test:<name>`,
/// with these effects, in any slot, and these other files.
pub(crate) fn world(tag: &str, enchantments: &[(&str, Value)], files: &[(&str, &str)]) -> Probe {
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

pub(crate) fn enchanted(id: &str, enchantment: &str, level: i32) -> Stack {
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

/// Name of the block at `p`.
fn block(p: &Probe, at: [i32; 3]) -> String {
    p.s.state_name(p.s.get(at)).trim_start_matches("minecraft:").to_owned()
}

/// Bolts of lightning in the world, by position.
fn bolts(p: &Probe) -> Vec<[f64; 3]> {
    p.s.mobs.mounts.bolts.iter().map(|b| b.pos).collect()
}

/// The effects a pack gives a weapon act on the world around its victim: block replaced, blocks of a
/// disk, properties of the block, creature summoned, particles shown and function run by the victim.
/// Fails on the code before: none of these effects existed.
#[test]
fn a_pack_enchantment_acts_on_the_world() {
    let state = |id: &str| json!({"type": "minecraft:simple", "state": {"id": id}});
    let below = json!([0, -1, 0]);
    let on_victim = |effect: Value| json!({"minecraft:post_attack": [{"enchanted": "attacker", "affected": "victim", "effect": effect}]});
    let particles = json!({
        "type": "minecraft:spawn_particles", "particle": {"type": "minecraft:flame"},
        "horizontal_position": {"type": "minecraft:entity_position"},
        "vertical_position": {"type": "minecraft:entity_position", "offset": 0.5},
        "horizontal_velocity": {}, "vertical_velocity": {"base": 0.25}, "speed": 1.0
    });
    let mut p = world(
        "m12-world",
        &[
            ("golden", on_victim(json!({
                "type": "minecraft:replace_block", "block_state": state("minecraft:gold_block"), "offset": below,
                "predicate": {"type": "minecraft:matching_blocks", "blocks": "minecraft:grass_block"}
            }))),
            ("disk", on_victim(json!({
                "type": "minecraft:replace_disk", "block_state": state("minecraft:stone"), "offset": below,
                "radius": {"type": "minecraft:linear", "base": 1.0, "per_level_above_first": 1.0}, "height": 1.0
            }))),
            ("waxing", on_victim(json!({
                "type": "minecraft:set_block_properties", "properties": {"age": "5", "unknown": "1"}
            }))),
            ("caller", on_victim(json!({"type": "minecraft:summon_entity", "entity": ["minecraft:chicken"]}))),
            ("sparks", on_victim(particles)),
            ("scribe", on_victim(json!({"type": "minecraft:run_function", "function": "test:mark"}))),
        ],
        &[("data/test/function/mark.mcfunction", "setblock ~ ~4 ~ minecraft:diamond_block\nsay hidden\n")],
    );
    let hit = |p: &mut Probe, name: &str, x: f64| {
        let mut m = sturdy(p, Kind::Pig, [x, G, 2.5]);
        arm(p, enchanted("minecraft:stick", &format!("test:{name}"), 2));
        let _ = p.take_events();
        p.s.player_attack_mob(&mut m);
        let id = m.id;
        p.s.add_mob(m);
        id
    };
    hit(&mut p, "golden", 0.5);
    assert_eq!(block(&p, [0, -61, 2]), "gold_block");
    hit(&mut p, "golden", 0.5);
    assert_eq!(block(&p, [0, -61, 2]), "gold_block", "no longer grass: left alone");
    // Level 2: the cells whose centre is less than 2 blocks away.
    hit(&mut p, "disk", 8.5);
    let replaced = |p: &Probe, dx: i32, dz: i32| block(p, [8 + dx, -61, 2 + dz]) == "stone";
    for (dx, dz, expected) in [(0, 0, true), (1, 1, true), (-1, 0, true), (2, 0, false), (0, -2, false), (2, 1, false)] {
        assert_eq!(replaced(&p, dx, dz), expected, "disk {dx} {dz}");
    }
    p.run("setblock 16 -61 2 minecraft:farmland\nsetblock 16 -60 2 minecraft:wheat[age=1]");
    hit(&mut p, "waxing", 16.5);
    let wheat = crate::blocks::probe::state_string(&p.s, p.s.get([16, -60, 2]));
    assert_eq!(wheat, "minecraft:wheat[age=5]");
    let chickens = |p: &Probe| p.s.mobs.list.iter().filter(|m| m.kind == Kind::Chicken).map(|m| m.pos()).collect::<Vec<_>>();
    let before = chickens(&p).len();
    hit(&mut p, "caller", 3.25);
    let born = chickens(&p);
    assert_eq!(born.len(), before + 1, "{born:?}");
    assert!(born.contains(&[3.25, G, 2.5]), "born where the victim stands: {born:?}");
    hit(&mut p, "sparks", 0.5);
    let shown: Vec<_> = p
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Particles(l) if l.count == 0 && l.delta[1] == 0.25 => Some((l.pos, l.speed)),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [([0.5, G + 0.5, 2.5], [1.0; 3])]);
    hit(&mut p, "scribe", 20.5);
    assert_eq!(block(&p, [20, -56, 2]), "air", "run once the victim is back in the world");
    p.s.game_tick();
    assert_eq!(block(&p, [20, -56, 2]), "diamond_block");
}

/// `hit_block` effects: a player's item acts on the block it starts to break, a pack's bow on the
/// block its arrow strikes; the conditions see that block. Fails on the code before: only the
/// lightning of a trident on a lightning rod existed.
#[test]
fn a_pack_enchantment_acts_on_the_struck_block() {
    let turned = |only: &str| {
        json!({"minecraft:hit_block": [{
            "effect": {"type": "minecraft:replace_block", "block_state": {"type": "minecraft:simple", "state": {"id": "minecraft:glass"}}},
            "requirements": {"type": "minecraft:match_block", "block": only}
        }]})
    };
    let mut p = world("m12-struck", &[("glazier", turned("minecraft:stone"))], &[]);
    p.run("setblock 1 -60 2 minecraft:stone\nsetblock 2 -60 2 minecraft:bricks\nsetblock 6 -60 2 minecraft:stone");
    p.s.loaded = true;
    arm(&mut p, enchanted("minecraft:stick", "test:glazier", 1));
    for x in [1, 2] {
        p.s.on_action(0, [x, -60, 2], 1, 1);
        p.s.on_action(1, [x, -60, 2], 1, 2);
    }
    assert_eq!((block(&p, [1, -60, 2]), block(&p, [2, -60, 2])), ("glass".to_owned(), "bricks".to_owned()));
    let arrow = Stack { id: "minecraft:arrow".into(), count: 1, components: None };
    let id = p.s.proj_new_id();
    let mut shot = Proj::new(PKind::Arrow, id, [6.5, -59.5, 0.5], arrow);
    shot.weapon = Some(enchanted("minecraft:bow", "test:glazier", 1));
    p.s.proj_hit_block(&mut shot, BlockHit { loc: [6.5, -59.5, 2.0], pos: [6, -60, 2], face: 2, inside: false, border: false });
    assert_eq!(block(&p, [6, -60, 2]), "glass", "struck by an arrow");
}

/// Channeling from the data: a thrown trident calls a bolt on its victim and on a lightning rod only
/// during a thunderstorm and under the open sky, and a pack that changes the enchantment is obeyed.
/// Fails on the code before for the pack's part: the bolt was written in the code.
#[test]
fn channeling_follows_its_definition() {
    let storm = |p: &mut Probe, on: f32| {
        p.s.life.weather.rain_level = on;
        p.s.life.weather.thunder_level = on;
    };
    let throw = |p: &mut Probe, on_block: bool| {
        p.s.mobs.mounts.bolts.clear();
        let id = p.s.proj_new_id();
        let mut t = Proj::new(PKind::Trident, id, [4.5, -58.5, 0.5], enchanted("minecraft:trident", "minecraft:channeling", 1));
        t.owner = Some(p.s.uuid);
        t.vel = [0.0, 0.0, 1.0];
        if on_block {
            let loc = [4.5, -59.5, 2.4];
            p.s.proj_hit_block(&mut t, BlockHit { loc, pos: [4, -60, 2], face: 2, inside: false, border: false });
        } else {
            let pig = sturdy(p, Kind::Pig, [8.5, G, 2.5]);
            let id = pig.id;
            p.s.add_mob(pig);
            p.s.proj_hit_entity(&mut t, EntityHit { ent: Target::Living(Ent::Mob(id)), loc: [8.5, -59.5, 2.5] });
        }
        bolts(p)
    };
    let mut p = world("m12-channeling", &[], &[]);
    p.run("setblock 4 -60 2 minecraft:lightning_rod");
    for on_block in [false, true] {
        assert!(throw(&mut p, on_block).is_empty(), "dry weather, block {on_block}");
    }
    storm(&mut p, 1.0);
    assert_eq!(throw(&mut p, false), [[8.5, G, 2.5]]);
    assert_eq!(p.s.mobs.mounts.bolts[0].cause, Some(p.s.player_id), "called by the player");
    let on_rod = throw(&mut p, true);
    assert_eq!(on_rod.len(), 1, "on the lightning rod");
    assert!((on_rod[0][2] - 2.4).abs() < 1e-9, "where it struck: {on_rod:?}");
    p.run("setblock 8 -50 2 minecraft:stone\nsetblock 4 -50 2 minecraft:stone\nsetblock 4 -60 2 minecraft:stone");
    assert!(throw(&mut p, true).is_empty(), "an ordinary block");
    // The same enchantment redefined: a bolt in any weather.
    let effect = json!({"type": "minecraft:summon_entity", "entity": "minecraft:lightning_bolt"});
    let definition = json!({
        "description": "test", "supported_items": "#minecraft:enchantable/trident", "weight": 1, "max_level": 1,
        "min_cost": {"base": 1, "per_level_above_first": 0}, "max_cost": {"base": 2, "per_level_above_first": 0},
        "anvil_cost": 1, "slots": ["mainhand"],
        "effects": {"minecraft:post_attack": [{"enchanted": "attacker", "affected": "damaging_entity", "effect": effect}]}
    });
    let mut p = world("m12-channeling-pack", &[], &[("data/minecraft/enchantment/channeling.json", &definition.to_string())]);
    assert_eq!(throw(&mut p, false), [[4.5, -58.5, 0.5]], "on the trident, without a storm");
}

/// Two attributes tied to the place, plus an effect of each tick, given by a pack.
fn worn_effects() -> Value {
    let on_gold = json!({"type": "minecraft:location_check", "offsetY": -1, "predicate": {"block": {"blocks": "minecraft:gold_block"}}});
    json!({
        "minecraft:location_changed": [{
            "effect": {"type": "minecraft:all_of", "effects": [
                {
                    "type": "minecraft:attribute", "attribute": "minecraft:scale", "id": "test:tall",
                    "amount": {"type": "minecraft:linear", "base": 0.5, "per_level_above_first": 0.25}, "operation": "add_value"
                },
                {
                    "type": "minecraft:attribute", "attribute": "minecraft:armor_toughness", "id": "test:tough",
                    "amount": 3.0, "operation": "add_value"
                }
            ]},
            "requirements": on_gold
        }],
        "minecraft:tick": [{
            "effect": {"type": "minecraft:ignite", "duration": 2.0},
            "requirements": {"type": "minecraft:entity_properties", "entity": "this", "predicate": {"minecraft:location": {"block": {"blocks": "minecraft:short_grass"}}}}
        }]
    })
}

/// The effects `location_changed` and `tick` of a pack's enchantment, in any slot, on the player and
/// on a creature: the attribute comes on the block its conditions name and leaves with it, with the
/// item, or when the player becomes a spectator. Fails on the code before: only the boots' Soul Speed
/// and Frost Walker existed, by their name.
#[test]
fn a_worn_pack_enchantment_acts_where_its_wearer_stands() {
    let mut p = world("m12-worn", &[("tall", worn_effects())], &[]);
    p.run("setblock 4 -61 4 minecraft:gold_block\nsetblock 6 -60 4 minecraft:short_grass");
    let scale = |p: &Probe| p.s.player_attribute("minecraft:scale");
    let stand = |p: &mut Probe, x: f64| {
        p.s.pos = [x, G, 4.5];
        p.s.on_ground = true;
        p.s.vitals_tick();
    };
    const HEAD: usize = 5;
    p.s.slots[HEAD] = Some(enchanted("minecraft:carved_pumpkin", "test:tall", 2));
    stand(&mut p, 2.5);
    assert_eq!(scale(&p), 1.0, "on grass");
    stand(&mut p, 4.5);
    assert_eq!(scale(&p), 1.75, "level 2, on gold");
    stand(&mut p, 2.5);
    assert_eq!(scale(&p), 1.0, "gold left");
    stand(&mut p, 4.5);
    p.s.slots[HEAD] = None;
    stand(&mut p, 4.5);
    assert_eq!(scale(&p), 1.0, "item removed");
    // In the hand and the off hand at once: one modifier for each slot.
    let hand = 36 + p.s.held as usize;
    p.s.slots[hand] = Some(enchanted("minecraft:stick", "test:tall", 1));
    p.s.slots[45] = Some(enchanted("minecraft:stick", "test:tall", 1));
    stand(&mut p, 4.5);
    assert_eq!(scale(&p), 2.0, "both hands");
    p.s.game_mode = 3;
    stand(&mut p, 4.5);
    assert_eq!(scale(&p), 1.0, "spectator");
    p.s.game_mode = 0;
    stand(&mut p, 4.5);
    assert_eq!(scale(&p), 2.0, "back in the game");
    p.s.life.vit.fire = 0;
    stand(&mut p, 6.5);
    assert!(p.s.life.vit.fire > 0, "set alight by the effect of each tick");
    // A creature, by its body slot.
    const BODY: usize = 6;
    let mut m = sturdy(&mut p, Kind::Wolf, [4.5, G, 4.5]);
    m.equipment[BODY] = Some(enchanted("minecraft:wolf_armor", "test:tall", 1));
    m.on_ground = true;
    p.s.mob_worn_location(&mut m);
    assert_eq!(m.attrs.toughness.value(), 3.0, "wolf on gold");
    m.set_pos([2.5, G, 4.5]);
    p.s.mob_worn_location(&mut m);
    assert_eq!(m.attrs.toughness.value(), 0.0, "wolf off the gold");
}

/// The curses act through their definition: a pack's enchantment keeps a worn piece on, in the menu
/// and on a right click with another one, and another makes an item vanish at death. Fails on the
/// code before: only the two curses of the game did, by their name.
#[test]
fn a_pack_curse_binds_or_vanishes() {
    let mut p = world(
        "m12-curses",
        &[("stuck", json!({"minecraft:prevent_armor_change": {}})), ("fleeting", json!({"minecraft:prevent_equipment_drop": {}}))],
        &[],
    );
    p.s.game_mode = 0;
    const HEAD: usize = 5;
    let plain = |id: &str| Stack { id: id.into(), count: 1, components: None };
    let mut taken = |worn: Stack| {
        p.s.slots[HEAD] = Some(worn);
        p.s.with_menu(false, |m, inv, env| m.click(env, inv, HEAD as i16, 0, 1));
        let left = p.s.slots[HEAD].is_none();
        p.s.slots.iter_mut().for_each(|s| *s = None);
        left
    };
    assert!(taken(plain("minecraft:iron_helmet")), "setup: a plain helmet comes off");
    assert!(!taken(enchanted("minecraft:iron_helmet", "test:stuck", 1)));
    assert!(!taken(enchanted("minecraft:iron_helmet", "minecraft:binding_curse", 1)));
    assert!(taken(enchanted("minecraft:iron_helmet", "test:fleeting", 1)));
    p.s.slots[36] = Some(enchanted("minecraft:diamond", "test:fleeting", 1));
    p.s.slots[37] = Some(plain("minecraft:emerald"));
    p.s.life.vit.cooldown = 0;
    p.s.hurt("minecraft:generic_kill", 1000.0);
    assert!(p.s.life.vit.dead, "setup: dead");
    let fallen: Vec<String> = p.s.life.drops.iter().map(|d| d.stack.id.to_string()).collect();
    assert_eq!(fallen, ["minecraft:emerald"]);
}
