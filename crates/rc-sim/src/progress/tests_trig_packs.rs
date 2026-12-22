//! Criteria only a data pack writes: tags of recipes and loot tables, potion predicates, named
//! predicates about the lightning and the cause of an explosion, and awards that go on after a
//! reward function replaced the advancements. Fresh flat world: the 26.3 data cache and the
//! client jar are required (absent: FAILURE).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;
use serde_json::{Value, json};

use super::{block_cond, typed_cause_ok};
use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::progress::Tree;
use crate::tests_g3f13::{finish, open};

const RAID_WON: &str = "minecraft:hero_of_the_village";

fn write_pack_file(world: &Path, path: &str, text: &str) {
    let file = world.join("datapacks").join("x").join(path);
    std::fs::create_dir_all(file.parent().expect("folder")).expect("pack folder");
    std::fs::write(file, text).expect("pack file");
}

/// Writes data pack `x` with `files` into the world, then reloads the packs.
fn add_pack(p: &mut Probe, world: &Path, files: &[(&str, Value)]) {
    write_pack_file(world, "pack.mcmeta", r#"{"pack":{"description":"x","min_format":121,"max_format":121}}"#);
    for (path, json) in files {
        write_pack_file(world, path, &json.to_string());
    }
    let src = p.s.server_source();
    assert!(p.s.perform(src, "reload").0, "reload refused");
}

fn criterion(trigger: &str, conditions: Value) -> Value {
    json!({ "trigger": trigger, "conditions": conditions })
}

/// The player's advancements replaced by `list` (one criterion each), none obtained.
fn only(p: &mut Probe, list: &[(&str, Value)]) {
    p.s.prog.got.iter_mut().flatten().for_each(|date| *date = None);
    let raw: BTreeMap<String, Value> =
        list.iter().map(|(id, c)| ((*id).to_owned(), json!({ "criteria": { "c": c } }))).collect();
    p.s.prog.reload(Arc::new(Tree::build(raw)));
}

/// Advancements done, by identifier.
fn done(p: &Probe) -> Vec<&str> {
    let t = &p.s.prog.tree;
    (0..t.list.len()).filter(|&a| p.s.prog.done(a)).map(|a| t.list[a].id.as_str()).collect()
}

fn stack(id: &str, components: &[(&str, Nbt)]) -> Stack {
    let c = components.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect::<Vec<_>>();
    Stack { id: id.into(), count: 1, components: (!c.is_empty()).then_some(Nbt::Compound(c)) }
}

/// The first criterion awarded takes the pack away: its own announcement still names it, the
/// other advancements of the pack hit by the same event still give their rewards (once, and only
/// when complete), and one of the base game is awarded where it now is. Old code: the numbers of
/// the old tree used in the new one (panic, or another advancement awarded).
#[test]
fn awards_go_on_when_a_reward_takes_their_pack_away() {
    let (mut p, dir) = open("awards-pack-gone");
    let won = || json!({ "trigger": RAID_WON });
    let never = json!({ "trigger": "minecraft:impossible" });
    let display = json!({ "icon": { "id": "minecraft:stone" }, "title": "Packed", "description": "d",
                          "background": "minecraft:block/stone" });
    write_pack_file(&dir, "data/a/function/leave.mcfunction", "datapack disable \"file/x\"\n");
    let pack = [
        (
            "data/a/advancement/first.json",
            json!({ "criteria": { "c": won() }, "display": display, "rewards": { "function": "a:leave" } }),
        ),
        ("data/a/advancement/one.json", json!({ "criteria": { "c": won() }, "rewards": { "experience": 1 } })),
        (
            "data/a/advancement/two.json",
            json!({ "criteria": { "c": won(), "d": won() }, "rewards": { "experience": 10 } }),
        ),
        (
            "data/a/advancement/or.json",
            json!({ "criteria": { "c": won(), "d": won() }, "requirements": [["c", "d"]], "rewards": { "experience": 1000 } }),
        ),
        (
            "data/a/advancement/half.json",
            json!({ "criteria": { "c": won(), "d": never }, "rewards": { "experience": 10_000 } }),
        ),
    ];
    add_pack(&mut p, &dir, &pack);
    assert!(p.s.prog.tree.get("a:first").is_some(), "pack not loaded");
    let _ = p.take_events();
    let before = p.s.life.vit.xp_total;
    p.s.trig_simple(RAID_WON);
    assert!(p.s.prog.tree.get("a:first").is_none(), "pack still there");
    let base = "minecraft:adventure/hero_of_the_village";
    assert_eq!(done(&p), [base], "awarded in the new tree");
    let hero = p.s.prog.tree.list[p.s.prog.tree.get(base).expect("advancement")].rewards["experience"].as_i64();
    let gained = i64::from(p.s.life.vit.xp_total - before);
    assert_eq!(gained, 1011 + hero.expect("experience"), "rewards of the advancements that are gone");
    let chat: Vec<String> =
        p.take_events().iter().filter(|e| matches!(e, Event::Chat { .. })).map(|e| format!("{e:?}")).collect();
    assert!(chat.iter().any(|c| c.contains("Packed")), "announcement of the first: {chat:?}");
    finish(p, dir);
}

/// The first criterion awarded reloads a pack that has gained an advancement since: the next one is
/// awarded where the new tree holds it, its criterion found by name. Old code: the old number, one
/// advancement off.
#[test]
fn awards_follow_their_advancement_through_a_reload() {
    let (mut p, dir) = open("awards-reload");
    let won = || json!({ "trigger": RAID_WON });
    write_pack_file(&dir, "data/a/function/again.mcfunction", "reload\n");
    let pack = [
        ("data/a/advancement/first.json", json!({ "criteria": { "c": won() }, "rewards": { "function": "a:again" } })),
        ("data/a/advancement/second.json", json!({ "criteria": { "m": won() }, "rewards": { "experience": 3 } })),
    ];
    add_pack(&mut p, &dir, &pack);
    let never = json!({ "trigger": "minecraft:impossible" });
    write_pack_file(&dir, "data/a/advancement/before.json", &json!({ "criteria": { "c": never } }).to_string());
    let second = json!({ "criteria": { "a": never, "m": won() }, "requirements": [["a", "m"]] });
    write_pack_file(&dir, "data/a/advancement/second.json", &second.to_string());
    let before = p.s.life.vit.xp_total;
    p.s.trig_simple(RAID_WON);
    assert!(p.s.prog.tree.get("a:before").is_some(), "pack not read again");
    for id in ["a:first", "a:second", "minecraft:adventure/hero_of_the_village"] {
        assert!(done(&p).contains(&id), "{id} not awarded: {:?}", done(&p));
    }
    assert!(!done(&p).contains(&"a:before"), "another advancement awarded");
    assert_eq!(p.s.life.vit.xp_total - before, 103, "rewards of the advancements that were hit");
    finish(p, dir);
}

/// A tag of recipes or of loot tables of the pack selects its members, and them alone. Old code:
/// the tag compared as an identifier, never met.
#[test]
fn recipe_and_loot_table_tags_select_their_members() {
    let (mut p, dir) = open("criteria-tags");
    let one = |trigger: &str, conditions: Value| json!({ "criteria": { "c": criterion(trigger, conditions) } });
    let pack = [
        ("data/a/tags/recipe/wood.json", json!({ "values": ["minecraft:stick", "#a:more"] })),
        ("data/a/tags/recipe/more.json", json!({ "values": ["minecraft:ladder"] })),
        ("data/a/tags/loot_table/chests.json", json!({ "values": ["minecraft:chests/igloo_chest"] })),
        ("data/a/advancement/known.json", one("minecraft:recipe_unlocked", json!({ "recipes": "#a:wood" }))),
        (
            "data/a/advancement/made.json",
            one(
                "minecraft:recipe_crafted",
                json!({ "recipes": "#a:wood", "ingredients": [{ "items": "minecraft:bamboo" }] }),
            ),
        ),
        (
            "data/a/advancement/found.json",
            one("minecraft:player_generates_container_loot", json!({ "loot_tables": "#a:chests" })),
        ),
    ];
    add_pack(&mut p, &dir, &pack);
    let is_done = |p: &Probe, id: &str| p.s.prog.done(p.s.prog.tree.get(id).expect("advancement"));
    let bamboo = [stack("minecraft:bamboo", &[])];
    p.s.trig_recipes_unlocked(&["minecraft:beacon".to_owned()]);
    p.s.trig_recipe_crafted("minecraft:recipe_crafted", "minecraft:beacon", &bamboo);
    p.s.trig_recipe_crafted("minecraft:recipe_crafted", "minecraft:stick", &[]);
    p.s.trig_container_loot("minecraft:chests/bastion_treasure");
    for id in ["a:known", "a:made", "a:found"] {
        assert!(!is_done(&p, id), "{id} met by a stranger to its tag or without its ingredient");
    }
    p.s.trig_recipes_unlocked(&["minecraft:ladder".to_owned()]);
    p.s.trig_recipe_crafted("minecraft:recipe_crafted", "minecraft:stick", &bamboo);
    p.s.trig_container_loot("minecraft:chests/igloo_chest");
    for id in ["a:known", "a:made", "a:found"] {
        assert!(is_done(&p, id), "{id} not met by a member of its tag");
    }
    finish(p, dir);
}

/// `brewed_potion` reads its `potion` as the component predicate (potions, effects, custom ones
/// included), and an empty bottle taken back from the stand is no brewed potion. Old code: the
/// predicate never met, the brewing advancement given by a glass bottle.
#[test]
fn brewed_potion_reads_the_potion_contents() {
    let (mut p, dir) = open("brewed-potion");
    let brewed = |potion: Value| criterion("minecraft:brewed_potion", json!({ "potion": potion }));
    let poison = json!({ "contains": [{ "minecraft:poison": { "amplifier": { "min": 1 } } }] });
    let list = [
        ("t:any", json!({ "trigger": "minecraft:brewed_potion" })),
        ("t:healing", brewed(json!({ "potions": "minecraft:healing" }))),
        ("t:healing_and_poison", brewed(json!({ "potions": ["minecraft:healing"], "effects": poison }))),
        ("t:old_form", brewed(json!("minecraft:healing"))),
    ];
    let bottle = |contents: Nbt| stack("minecraft:potion", &[("minecraft:potion_contents", contents)]);
    let of = |potion: &str| ("potion".to_owned(), Nbt::String(potion.into()));
    let strong_poison = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:poison".into())),
        ("amplifier".into(), Nbt::Byte(1)),
        ("duration".into(), Nbt::Int(100)),
    ]);
    let mixed = Nbt::Compound(vec![of("minecraft:healing"), ("custom_effects".into(), Nbt::List(vec![strong_poison]))]);
    let cases: [(Stack, &[&str]); 5] = [
        (stack("minecraft:glass_bottle", &[]), &[]),
        (stack("minecraft:potion", &[]), &["t:any"]),
        (bottle(Nbt::Compound(vec![of("minecraft:poison")])), &["t:any"]),
        (bottle(Nbt::Compound(vec![of("minecraft:healing")])), &["t:any", "t:healing"]),
        (bottle(mixed), &["t:any", "t:healing", "t:healing_and_poison"]),
    ];
    for (taken, met) in cases {
        only(&mut p, &list);
        p.s.s9_brewed(std::slice::from_ref(&taken));
        assert_eq!(done(&p), met, "{taken:?}");
    }
    finish(p, dir);
}

/// The cause of `fall_after_explosion` and the `lightning` of `lightning_strike` are conditions of
/// any kind: named in the pack, inverted, combined, or not about the entity. Old code: a named
/// cause always refused, a named lightning always accepted.
#[test]
fn named_predicates_about_a_blast_and_a_lightning_bolt() {
    let (mut p, dir) = open("named-causes");
    let is = |ty: &str| json!({ "type": "minecraft:entity_properties", "entity": "this", "predicate": { "minecraft:entity_type": ty } });
    for (name, predicate) in [
        ("wind", is("minecraft:wind_charge")),
        ("bolt", is("minecraft:lightning_bolt")),
        ("pig", is("minecraft:pig")),
        ("rain", json!({ "type": "minecraft:weather_check", "raining": true })),
    ] {
        p.s.life.pack.insert_test_file(&format!("t:predicate/{name}"), &predicate.to_string());
    }
    p.s.life.weather.raining = false;
    let not = |term: Value| json!({ "type": "minecraft:inverted", "term": term });
    let either = json!({ "type": "minecraft:any_of", "terms": ["t:wind", "t:bolt"] });
    let both = json!({ "type": "minecraft:all_of", "terms": ["t:wind", "t:bolt"] });
    // Condition, met by a wind charge, met by a lightning bolt.
    let cases = [
        (json!("t:wind"), true, false),
        (json!("t:bolt"), false, true),
        (json!("t:pig"), false, false),
        (json!("t:missing"), false, false),
        (not(json!("t:pig")), true, true),
        (not(json!("t:wind")), false, true),
        (either, true, true),
        (both, false, false),
        (json!("t:rain"), false, false),
        (not(json!("t:rain")), true, true),
        (is("minecraft:wind_charge"), true, false),
        (is("minecraft:lightning_bolt"), false, true),
    ];
    let at = p.s.pos;
    for (condition, wind, bolt) in cases {
        assert_eq!(typed_cause_ok(&p.s, Some(&condition), Some("minecraft:wind_charge")), wind, "cause {condition}");
        assert!(!typed_cause_ok(&p.s, Some(&condition), None), "no cause {condition}");
        only(&mut p, &[("t:strike", criterion("minecraft:lightning_strike", json!({ "lightning": condition })))]);
        p.s.trig_lightning_strike(at, 0, &[], &[]);
        assert_eq!(!done(&p).is_empty(), bolt, "lightning {condition}");
    }
    assert!(typed_cause_ok(&p.s, None, None) && typed_cause_ok(&p.s, Some(&Value::Null), None), "no condition");
    finish(p, dir);
}

/// Block conditions read in place: the set under either name, the state properties, neither.
#[test]
fn block_conditions_read_the_set_and_the_state() {
    let (p, dir) = open("block-conditions");
    let state = |name: &str| p.s.data.default_state_of(name).expect("state");
    let (honey, hive) = (state("minecraft:honey_block"), state("minecraft:beehive"));
    // Condition, met by honey, met by an empty hive.
    let cases = [
        (json!({}), true, true),
        (json!({ "blocks": "minecraft:honey_block" }), true, false),
        (json!({ "block": "minecraft:beehive", "blocks": "minecraft:honey_block" }), false, true),
        (json!({ "blocks": "#minecraft:beehives", "state": { "honey_level": "0" } }), false, true),
        (json!({ "blocks": "#minecraft:beehives", "state": { "honey_level": "5" } }), false, false),
        (json!({ "state": { "honey_level": "0" } }), false, true),
    ];
    for (c, met_by_honey, met_by_hive) in cases {
        assert_eq!((block_cond(&p.s, &c, honey), block_cond(&p.s, &c, hive)), (met_by_honey, met_by_hive), "{c}");
    }
    finish(p, dir);
}

/// `using_item` reads the item of the hand in use, either hand.
#[test]
fn using_item_reads_the_hand_in_use() {
    let (mut p, dir) = open("using-item");
    let criterion = criterion("minecraft:using_item", json!({ "item": { "items": "minecraft:shield" } }));
    p.s.held = 3;
    for (slot, hand, met) in [(39, 0, true), (39, 1, false), (45, 1, true), (45, 0, false)] {
        only(&mut p, &[("t:using", criterion.clone())]);
        p.s.slots.iter_mut().for_each(|s| *s = None);
        p.s.slots[slot] = Some(stack("minecraft:shield", &[]));
        p.s.life.vit.using = Some((hand, 100));
        p.s.trig_tick();
        assert_eq!(!done(&p).is_empty(), met, "slot {slot}, hand {hand}");
    }
    finish(p, dir);
}
