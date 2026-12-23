//! Loot tables and predicates against the world they are drawn in: the entity a block leaves the
//! world by, the enchantments of whoever strikes, names written for an entity, what a predicate
//! reads of an entity or a block, environment attributes. Fresh flat world; the 26.3 data cache and
//! the client jar are required (absent: FAILURE).

use rc_proto::nbt::Nbt;
use serde_json::{Value, json};

use crate::block_loot::{BlockRemoval, Breaker};
use crate::blocks::P;
use crate::blocks::probe::{Probe, state_string};
use crate::commands::ents::E;
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::progress::pred::{Ctx, Who};

/// First layer of air of the flat world.
const G: i32 = -60;
/// Where the blocks and the entities of the tests go.
const AT: P = [5, G, 5];
const MIDDLE: [f64; 3] = [5.5, G as f64, 5.5];

fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    p.s.on_ground = true;
    p
}

fn put(p: &mut Probe, at: P, block: &str) {
    p.run(&format!("setblock {} {} {} {block}", at[0], at[1], at[2]));
}

/// Adds file `key` to the packs of the world.
fn file(p: &mut Probe, key: &str, json: &Value) {
    p.s.life.pack.insert_test_file(key, &json.to_string());
}

/// Items `id` on the ground.
fn on_ground(p: &Probe, id: &str) -> i32 {
    p.s.life.drops.iter().filter(|d| !d.is_removed() && d.stack.id == id).map(|d| d.stack.count).sum()
}

fn count(stacks: &[Stack], id: &str) -> i32 {
    stacks.iter().filter(|s| s.id == id).map(|s| s.count).sum()
}

fn with(id: &str, component: &str, value: Nbt) -> Stack {
    let mut s = Stack { id: id.into(), count: 1, components: None };
    crate::items::set_component(&mut s, component, value);
    s
}

fn compound(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

fn mob(p: &mut Probe, kind: Kind, setup: impl FnOnce(&mut Mob)) -> i32 {
    let mut m = p.s.new_mob(kind, MIDDLE, 0.0);
    m.persistent = true;
    setup(&mut m);
    let id = m.id;
    p.s.add_mob(m);
    id
}

/// Condition `v` for the player, where it stands.
fn holds(p: &Probe, v: &Value) -> bool {
    p.s.p_condition(v, &Ctx { this: Some(Who::E(E::Player)), origin: Some(p.s.pos), ..Ctx::default() })
}

/// What table `t:drawn` (one pool of one draw, these entries) gives for a cow killed by `by`.
fn drawn(p: &mut Probe, by: Option<Ent>, entries: &Value) -> Vec<Stack> {
    let table = json!({"type": "minecraft:entity", "pools": [{"rolls": 1, "entries": entries}]});
    file(p, "t:loot_table/drawn", &table);
    let cow = p.s.new_mob(Kind::Cow, MIDDLE, 0.0);
    p.s.entity_loot(&cow, "minecraft:mob_attack", by, false, "t:drawn")
}

// ---------- Blocks nobody breaks ----------

/// A chorus flower whose plant is taken away falls without leaving anything; the one an arrow hits
/// drops. Snow that loses its support gives nothing, walked down by a creature it gives its
/// snowballs. Fails on the code before: every block fell as if somebody had broken it.
#[test]
fn a_block_nobody_breaks_keeps_what_needs_somebody() {
    let mut p = world("m22-nobody");
    put(&mut p, [5, G, 5], "minecraft:end_stone");
    put(&mut p, [5, G + 1, 5], "minecraft:chorus_plant[down=true,up=true]");
    put(&mut p, [5, G + 2, 5], "minecraft:chorus_flower");
    p.run("setblock 5 -59 5 minecraft:air\ntick 5");
    assert_eq!(state_string(&p.s, p.s.get([5, G + 2, 5])), "minecraft:air", "setup: the flower falls");
    assert_eq!(on_ground(&p, "minecraft:chorus_flower"), 0, "nobody broke it");

    put(&mut p, [5, G + 1, 5], "minecraft:chorus_flower");
    run(&mut p, "summon minecraft:arrow 5.5 -58.4 3.2 {Motion:[0.0d,0.0d,1.5d]}");
    for _ in 0..5 {
        p.s.game_tick();
        p.s.tick += 1;
    }
    assert_eq!(state_string(&p.s, p.s.get([5, G + 1, 5])), "minecraft:air", "setup: the arrow breaks it");
    assert_eq!(on_ground(&p, "minecraft:chorus_flower"), 1, "an arrow broke it");

    put(&mut p, [9, G, 5], "minecraft:stone");
    put(&mut p, [9, G + 1, 5], "minecraft:snow[layers=3]");
    p.run("setblock 9 -60 5 minecraft:air\ntick 5");
    assert_eq!(state_string(&p.s, p.s.get([9, G + 1, 5])), "minecraft:air", "setup: the snow falls");
    assert_eq!(on_ground(&p, "minecraft:snowball"), 0, "nobody shovelled it");
    put(&mut p, [9, G, 5], "minecraft:snow[layers=3]");
    let zombie = p.s.new_mob(Kind::Zombie, MIDDLE, 0.0);
    assert!(p.s.mob_destroy_block([9, G, 5], true, &zombie));
    p.run("tick 1");
    assert_eq!(on_ground(&p, "minecraft:snowball"), 3, "a creature broke it");
}

/// `loot … mine` run by the server mines for nobody. Fails on the code before: the flower dropped.
#[test]
fn the_server_mines_for_nobody() {
    let mut p = world("m22-mine");
    put(&mut p, AT, "minecraft:end_stone");
    put(&mut p, [5, G + 1, 5], "minecraft:chorus_flower");
    run(&mut p, "loot spawn 0 -58 0 mine 5 -59 5 minecraft:diamond_axe");
    assert_eq!(on_ground(&p, "minecraft:chorus_flower"), 0);
    let uuid = "@e[type=minecraft:pig,limit=1]";
    run(&mut p, "summon minecraft:pig 2 -60 2");
    run(&mut p, &format!("execute as {uuid} run loot spawn 0 -58 0 mine 5 -59 5 minecraft:diamond_axe"));
    assert_eq!(on_ground(&p, "minecraft:chorus_flower"), 1, "mined for the pig");
}

/// Tall grass blown up gives seeds like tall grass broken by hand, one time in eight, while its
/// other half is there. Fails on the code before: the explosion saw no other half, so never a seed.
#[test]
fn blown_up_tall_grass_gives_seeds() {
    let mut p = world("m22-grass");
    put(&mut p, AT, "minecraft:tall_grass[half=lower]");
    put(&mut p, [5, G + 1, 5], "minecraft:tall_grass[half=upper]");
    let state = p.s.get(AT);
    let blown = |p: &mut Probe| -> i32 {
        let how = BlockRemoval::Blown { radius: None, source: Breaker::Typed("minecraft:tnt") };
        (0..400).map(|_| count(&p.s.draw_block_loot(AT, state, how), "minecraft:wheat_seeds")).sum()
    };
    let seeds = blown(&mut p);
    assert!((20..=90).contains(&seeds), "{seeds} seeds out of 400");
    p.s.set_block([5, G + 1, 5], 0, crate::blocks::flag::CLIENTS);
    assert_eq!(blown(&mut p), 0, "without its upper half");
}

// ---------- Tables ----------

/// The Looting that counts is that of whoever strikes, creature or player, in the slot where the
/// enchantment works. Fails on the code before: only the player's was read.
#[test]
fn looting_counts_for_a_creature_too() {
    let mut p = world("m22-looting");
    let entry = json!([{"type": "minecraft:item", "name": "minecraft:bone", "modifier": {
        "type": "minecraft:enchanted_count_increase", "enchantment": "minecraft:looting", "count": 1}}]);
    let sword = || {
        Some(with("minecraft:iron_sword", "minecraft:enchantments", compound(&[("minecraft:looting", Nbt::Int(3))])))
    };
    let armed = mob(&mut p, Kind::Fox, |m| m.equipment[0] = sword());
    let wrong_hand = mob(&mut p, Kind::Fox, |m| m.equipment[1] = sword());
    p.s.slots[36 + p.s.held as usize] = sword();
    let bones = |p: &mut Probe, by| count(&drawn(p, by, &entry), "minecraft:bone");
    assert_eq!(bones(&mut p, Some(Ent::Player)), 4, "the player");
    assert_eq!(bones(&mut p, Some(Ent::Mob(armed))), 4, "a fox with the sword in its mouth");
    assert_eq!(bones(&mut p, Some(Ent::Mob(wrong_hand))), 1, "held in the other hand");
    assert_eq!(bones(&mut p, None), 1, "nobody");
}

/// Sets given by a tag: conditions of `any_of` and `all_of`, functions of a sequence, inputs of a
/// number provider. Fails on the code before: a tag was read as an empty set.
#[test]
fn a_tag_gives_its_members() {
    let mut p = world("m22-tags");
    let never = json!({"type": "minecraft:random_chance", "chance": 0.0});
    let always = json!({"type": "minecraft:all_of", "terms": []});
    file(&mut p, "t:predicate/never", &never);
    file(&mut p, "t:predicate/always", &always);
    file(&mut p, "t:tags/predicate/both", &json!({"values": ["t:never", "t:always"]}));
    file(&mut p, "t:item_modifier/three", &json!({"type": "minecraft:set_count", "count": 3}));
    file(&mut p, "t:item_modifier/more", &json!({"type": "minecraft:set_count", "count": 2, "add": true}));
    file(&mut p, "t:tags/item_modifier/both", &json!({"values": ["t:three", "t:more"]}));
    file(&mut p, "t:context_int_provider/four", &json!(4));
    file(&mut p, "t:context_int_provider/five", &json!(5));
    file(&mut p, "t:tags/context_int_provider/both", &json!({"values": ["t:four", "t:five"]}));
    for (kind, want) in [("minecraft:any_of", true), ("minecraft:all_of", false)] {
        let v = json!({"type": kind, "terms": "#t:both"});
        assert_eq!(holds(&p, &v), want, "{kind}");
        let entry = json!([{"type": "minecraft:item", "name": "minecraft:bone", "condition": v}]);
        assert_eq!(count(&drawn(&mut p, None, &entry), "minecraft:bone"), i32::from(want), "{kind} in a table");
    }
    let entry = json!([{"type": "minecraft:item", "name": "minecraft:bone",
        "modifier": {"type": "minecraft:sequence", "functions": "#t:both"}}]);
    assert_eq!(count(&drawn(&mut p, None, &entry), "minecraft:bone"), 5, "three then two more");
    let entry = json!([{"type": "minecraft:item", "name": "minecraft:bone", "modifier": {
        "type": "minecraft:set_count", "count": {"type": "minecraft:add", "inputs": "#t:both"}}}]);
    assert_eq!(count(&drawn(&mut p, None, &entry), "minecraft:bone"), 9, "four and five");
}

/// A group of a single entry fails when this entry does: the next choice is taken. Fails on the
/// code before: the group succeeded with nothing.
#[test]
fn a_group_of_one_fails_with_its_entry() {
    let mut p = world("m22-group");
    let never = json!({"type": "minecraft:random_chance", "chance": 0.0});
    let bone = json!({"type": "minecraft:item", "name": "minecraft:bone", "condition": never});
    let coal = json!({"type": "minecraft:item", "name": "minecraft:coal"});
    let choice = |group: Value| {
        json!([{"type": "minecraft:alternatives", "children": [
        {"type": "minecraft:group", "children": group}, coal.clone()]}])
    };
    assert_eq!(count(&drawn(&mut p, None, &choice(json!([bone]))), "minecraft:coal"), 1, "a group of one");
    assert_eq!(count(&drawn(&mut p, None, &choice(json!([bone, bone]))), "minecraft:coal"), 0, "a group of two");
}

/// Properties of a block copied in two times add up on the item. Fails on the code before: the
/// second copy erased the first.
#[test]
fn copied_block_properties_add_up() {
    let mut p = world("m22-copy");
    let copy = |property: &str| json!({"type": "minecraft:copy_state", "block": "minecraft:oak_stairs", "properties": [property]});
    let table = json!({"type": "minecraft:block", "pools": [{"rolls": 1, "entries": [
        {"type": "minecraft:item", "name": "minecraft:oak_stairs", "modifier": [copy("facing"), copy("half")]}]}]});
    file(&mut p, "loot_table/blocks/oak_stairs", &table);
    put(&mut p, AT, "minecraft:oak_stairs[facing=west,half=top]");
    let state = p.s.get(AT);
    let drops = p.s.block_drops(AT, state, None, Breaker::Nobody);
    let have = crate::items::component(&drops[0], "minecraft:block_state").expect("properties");
    let of = |k: &str| have.get(k).and_then(Nbt::as_str);
    assert_eq!((of("facing"), of("half")), (Some("west"), Some("top")));
}

/// Conditions read out of a loot table (criteria, `execute if predicate`): chances by enchantment
/// level, and bounds that are number providers. Fails on the code before: always false.
#[test]
fn conditions_read_out_of_a_table() {
    let mut p = world("m22-outside");
    file(&mut p, "t:context_int_provider/ten", &json!(10));
    p.s.slots[36 + p.s.held as usize] =
        Some(with("minecraft:iron_sword", "minecraft:enchantments", compound(&[("minecraft:looting", Nbt::Int(3))])));
    let bonus = |chances: Value| json!({"type": "minecraft:table_bonus", "enchantment": "minecraft:fortune", "chances": chances});
    assert!(holds(&p, &bonus(json!([1.0, 0.0]))), "without the enchantment: the first chance");
    assert!(!holds(&p, &bonus(json!([0.0, 1.0]))));
    let between = |max: Value| json!({"type": "minecraft:int_value_check", "value": 7, "test": {"min": 0, "max": max}});
    assert!(holds(&p, &between(json!("t:ten"))), "seven is below ten");
    assert!(!holds(&p, &between(json!({"type": "minecraft:sub", "left": "t:ten", "right": 5}))), "and above five");
    let bonus = json!({"type": "minecraft:random_chance_with_enchanted_bonus", "enchantment": "minecraft:looting",
        "unenchanted_chance": 0.0, "enchanted_chance": {"type": "minecraft:linear", "base": 0.0, "per_level_above_first": 0.5}});
    let ctx = |attacker| Ctx { attacker, origin: Some(p.s.pos), ..Ctx::default() };
    assert!(p.s.p_condition(&bonus, &ctx(Some(Who::E(E::Player)))), "a chance of one at the third level");
    assert!(!p.s.p_condition(&bonus, &ctx(None)), "nobody strikes");
}
