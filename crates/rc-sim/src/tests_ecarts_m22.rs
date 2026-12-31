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
use crate::minecart::{CKind, Cart};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::progress::pred::{Ctx, Who};
use crate::projectiles::physics::{EntityHit, Target};
use crate::projectiles::{PKind, Proj};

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

/// Entity predicate `pred` on `who`.
fn entity_is(p: &Probe, who: E, pred: Value) -> bool {
    p.s.p_entity(&pred, Some(Who::E(who)), Some(p.s.pos))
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

/// A group always succeeds, one of a single entry included (since 26.4.1): the next choice is not
/// taken. Fails on the code before: the group of one failed with its entry.
#[test]
fn a_group_of_one_always_succeeds() {
    let mut p = world("m22-group");
    let never = json!({"type": "minecraft:random_chance", "chance": 0.0});
    let bone = json!({"type": "minecraft:item", "name": "minecraft:bone", "condition": never});
    let coal = json!({"type": "minecraft:item", "name": "minecraft:coal"});
    let choice = |group: Value| {
        json!([{"type": "minecraft:alternatives", "children": [
        {"type": "minecraft:group", "children": group}, coal.clone()]}])
    };
    assert_eq!(count(&drawn(&mut p, None, &choice(json!([bone]))), "minecraft:coal"), 0, "a group of one");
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

    // The rain of the overworld does not fall in the Nether.
    (p.s.life.weather.raining, p.s.life.weather.rain_level) = (true, 1.0);
    for (dimension, want) in [("minecraft:overworld", true), ("minecraft:the_nether", false)] {
        let src = p.s.server_source();
        let rain = format!("execute in {dimension} if predicate {{type:\"minecraft:weather_check\",raining:true}}");
        assert_eq!(p.s.perform(src, &rain).0, want, "{dimension}");
    }
}

// ---------- Names written for an entity ----------

/// `set_name` and `set_lore` resolve their text for the entity they name, that of a creature being
/// killed included; without an entity the text is kept as written. Fails on the code before: the
/// score and the selector stayed as they were.
#[test]
fn names_are_resolved_for_their_entity() {
    let mut p = world("m22-names");
    run(&mut p, "scoreboard objectives add kills dummy");
    let fox = mob(&mut p, Kind::Fox, |_| {});
    run(&mut p, "scoreboard players set @e[type=minecraft:fox] kills 4");
    let score = json!({"score": {"name": "@s", "objective": "kills"}});
    let table = |f: Value| json!([{"type": "minecraft:item", "name": "minecraft:bone", "modifier": f}]);
    let name = |entity: Option<&str>| {
        let mut f = json!({"type": "minecraft:set_name", "name": score});
        if let Some(e) = entity {
            f["entity"] = e.into();
        }
        table(f)
    };
    let held = |s: &Stack, k: &str| crate::items::component(s, k).cloned().unwrap_or(Nbt::Compound(Vec::new()));
    let plain = |n: &Nbt| {
        rc_text::from_nbt(n).map(|c| rc_text::plain_string(&c, &rc_text::Lang::default())).unwrap_or_default()
    };
    let by = Some(Ent::Mob(fox));
    let s = drawn(&mut p, by, &name(Some("attacker")));
    assert_eq!(plain(&held(&s[0], "minecraft:custom_name")), "4", "the score of the attacker");
    let s = drawn(&mut p, by, &name(None));
    assert!(held(&s[0], "minecraft:custom_name").get("score").is_some(), "kept as written");
    let s = drawn(&mut p, None, &name(Some("attacker")));
    assert!(held(&s[0], "minecraft:custom_name").get("score").is_some(), "no such entity");

    let lore =
        json!({"type": "minecraft:set_lore", "entity": "this", "mode": "append", "lore": [{"selector": "@s"}, "x"]});
    let s = drawn(&mut p, by, &table(lore));
    let lines: Vec<String> = crate::nbtio::list(Some(&held(&s[0], "minecraft:lore"))).iter().map(plain).collect();
    // The cow being killed is in no list any more.
    assert_eq!(lines, ["entity.minecraft.cow", "x"], "the creature that dies");

    // The same function given to a command: `this` is whoever runs it.
    run(&mut p, "item replace entity @e[type=minecraft:fox] weapon.mainhand with minecraft:stick");
    let score = "{type:\"minecraft:set_name\",entity:\"this\",name:{score:{name:\"@s\",objective:\"kills\"}}}";
    run(&mut p, &format!("execute as @e[type=minecraft:fox] run item modify entity @s weapon.mainhand {score}"));
    let stick = p.s.mob_ref(fox).expect("fox").equipment[0].clone().expect("stick");
    assert_eq!(plain(&held(&stick, "minecraft:custom_name")), "4", "`item modify`");
}

// ---------- What a predicate reads of an entity ----------

/// Flags of an entity as the game sees them. Fails on the code before: a player flying with the
/// sneak key held was sneaking, one standing against a pool was dry, one seated in a floating boat
/// was in the water, and no creature was ever sprinting nor sneaking.
#[test]
fn flags_of_an_entity() {
    let mut p = world("m22-flags");
    let flag = |p: &Probe, who: E, f: &str| entity_is(p, who, json!({"minecraft:flags": {f: true}}));
    p.s.sneaking = true;
    p.s.update_player_pose();
    assert!(flag(&p, E::Player, "is_sneaking"));
    (p.s.flying, p.s.on_ground) = (true, false);
    p.s.update_player_pose();
    assert!(!flag(&p, E::Player, "is_sneaking"), "flying down is no crouching");
    (p.s.flying, p.s.sneaking) = (false, false);
    p.s.update_player_pose();

    p.run("fill 5 -61 5 7 -61 7 minecraft:water");
    p.s.pos = [4.8, -61.0, 6.5];
    p.run("setblock 4 -61 6 minecraft:air");
    assert!(flag(&p, E::Player, "is_in_water"), "the box reaches into the pool");
    p.s.pos = [4.5, -61.0, 6.5];
    assert!(!flag(&p, E::Player, "is_in_water"));

    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    let mut boat = Cart::new(CKind::Boat(oak), 9000, [6.5, -60.55, 6.5]);
    boat.boat.float.status = rc_physics::mounts::Status::InWater;
    p.s.cart_push(Box::new(boat));
    p.s.pos = [6.5, -60.36, 6.5];
    assert!(flag(&p, E::Player, "is_in_water"), "setup: swimming at this place");
    p.s.pcart.vehicle = Some(9000);
    assert!(!flag(&p, E::Player, "is_in_water"), "dry in the boat");
    p.s.pcart.vehicle = None;

    let ocelot = mob(&mut p, Kind::Ocelot, |m| m.surf.sprinting = true);
    assert!(flag(&p, E::Mob(ocelot), "is_sprinting"));
    let fox = mob(&mut p, Kind::Fox, |m| m.wild.flags |= 4);
    assert!(flag(&p, E::Mob(fox), "is_sneaking"));
    assert!(!flag(&p, E::Mob(fox), "is_sprinting"));
}

/// The components an entity carries, its variant among them, exact and by a partial predicate.
/// Fails on the code before: only a few variants were known, and a partial predicate read nothing
/// but the item predicates of a text.
#[test]
fn components_of_an_entity() {
    let mut p = world("m22-components");
    run(&mut p, "summon minecraft:axolotl 5.5 -60 5.5 {Variant:2}");
    run(&mut p, "summon minecraft:fox 5.5 -60 5.5 {Type:\"snow\",data:{den:\"north\"}}");
    run(&mut p, "summon minecraft:shulker 8.5 -60 8.5");
    let id = |p: &Probe, k: Kind| E::Mob(p.s.mobs.list.iter().find(|m| m.kind == k).expect("mob").id);
    let (axolotl, fox, shulker) = (id(&p, Kind::Axolotl), id(&p, Kind::Fox), id(&p, Kind::Shulker));
    let exact = |k: &str, v: Value| json!({"minecraft:components": {k: v}});
    assert!(entity_is(&p, axolotl, exact("minecraft:axolotl/variant", json!("gold"))));
    assert!(!entity_is(&p, axolotl, exact("minecraft:axolotl/variant", json!("lucy"))));
    assert!(entity_is(&p, fox, exact("minecraft:fox/variant", json!("snow"))));
    assert!(!entity_is(&p, fox, exact("minecraft:axolotl/variant", json!("gold"))), "not a component of a fox");
    let data = |v: Value| json!({"minecraft:predicates": {"minecraft:custom_data": v}});
    assert!(entity_is(&p, fox, data(json!({"den": "north"}))));
    assert!(!entity_is(&p, fox, data(json!({"den": "south"}))));
    for colour in ["white", "purple"] {
        assert!(!entity_is(&p, shulker, exact("minecraft:shulker/color", json!(colour))), "a shulker without a dye");
    }
    run(&mut p, "data merge entity @e[type=minecraft:shulker,limit=1] {Color:5b}");
    assert!(entity_is(&p, shulker, exact("minecraft:shulker/color", json!("lime"))), "dyed lime");
}

/// The block that acts on the movement of an item is a whole block below it, half a block below the
/// others; the slots of both hands go together; a sulfur cube has a size like the other cubes.
/// Fails on the code before on each of the three.
#[test]
fn ground_slots_and_size_of_an_entity() {
    let mut p = world("m22-ground");
    let on = |b: &str| json!({"minecraft:movement_affected_by": {"block": {"blocks": b}}});
    run(&mut p, "summon minecraft:item 5.5 -59.3 5.5 {Item:{id:\"minecraft:bone\"}}");
    let item = E::Item(p.s.life.drops.iter().find(|d| d.stack.id == "minecraft:bone").expect("item").id);
    let pig = mob(&mut p, Kind::Pig, |m| {
        let b = m.pos();
        m.set_pos([b[0], -59.3, b[2]]);
    });
    assert!(entity_is(&p, item, on("minecraft:grass_block")), "a block below the item");
    assert!(entity_is(&p, E::Mob(pig), on("minecraft:air")), "half a block below the pig");

    let hands = mob(&mut p, Kind::Zombie, |m| {
        m.equipment[0] = Some(Stack { id: "minecraft:stick".into(), count: 1, components: None });
        m.equipment[1] = Some(Stack { id: "minecraft:bone".into(), count: 1, components: None });
    });
    let slots = |range: &str, item: &str| json!({"minecraft:slots": {range: {"items": item}}});
    for (range, item, want) in [
        ("weapon.*", "minecraft:stick", true),
        ("weapon.*", "minecraft:bone", true),
        ("weapon.offhand", "minecraft:stick", false),
        ("weapon.mainhand", "minecraft:stick", true),
    ] {
        assert_eq!(entity_is(&p, E::Mob(hands), slots(range, item)), want, "{range} {item}");
    }

    run(&mut p, "summon minecraft:sulfur_cube 8.5 -60 8.5 {Size:1}");
    let cube = p.s.mobs.list.iter().find(|m| m.kind == Kind::SulfurCube).expect("cube").id;
    let size = |n: i32| json!({"minecraft:type_specific/cube_mob": {"size": n}});
    assert!(entity_is(&p, E::Mob(cube), size(2)));
    assert!(!entity_is(&p, E::Mob(cube), size(1)));
    assert!(!entity_is(&p, E::Mob(pig), size(1)));
}

// ---------- What a predicate reads of a block and of an item ----------

/// Components of the block entity and state of the fluid in a location predicate. Fails on the
/// code before: both were left out, so every block and every fluid passed.
#[test]
fn block_components_and_fluid_state() {
    let mut p = world("m22-block");
    put(&mut p, AT, "minecraft:chest");
    let empty = json!({"predicates": {"minecraft:container": {"items": {"size": 0}}}});
    let named = json!({"components": {"minecraft:custom_name": "Box"}});
    assert!(p.s.p_block(&empty, AT), "an empty chest");
    assert!(!p.s.p_block(&named, AT), "without a name");
    assert!(!p.s.p_block(&empty, [5, G - 1, 5]), "grass holds nothing, not even nothing");
    run(&mut p, "item replace block 5 -60 5 container.0 with minecraft:bone");
    run(&mut p, "data merge block 5 -60 5 {CustomName:\"Box\"}");
    assert!(!p.s.p_block(&empty, AT), "a chest with a bone");
    assert!(p.s.p_block(&named, AT), "with its name");

    put(&mut p, [9, G - 1, 9], "minecraft:water");
    let fluid = |state: Value| json!({"fluid": {"state": state}});
    let at = |p: &Probe, y: f64, v: Value| p.s.p_location(&v, 9.5, y, 9.5);
    let wet = f64::from(G) - 0.5;
    assert!(at(&p, wet, fluid(json!({"source": "true"}))));
    assert!(!at(&p, wet, fluid(json!({"source": "false"}))));
    assert!(at(&p, wet, fluid(json!({"level": "8"}))), "a source is full");
    assert!(!at(&p, wet, fluid(json!({"falling": "false"}))), "no such property");
    assert!(!at(&p, wet + 1.0, fluid(json!({"source": "false"}))), "no fluid, no property");
}

/// A partial predicate asks for the component it reads: a stone holds no container, even an empty
/// one, and no stored enchantment. Fails on the code before: absent counted as empty.
#[test]
fn a_partial_predicate_needs_its_component() {
    let p = world("m22-partial");
    let is = |p: &Probe, s: &Stack, k: &str, v: Value| p.s.p_item(&json!({"predicates": {k: v}}), Some(s));
    let plain = |id: &str| Stack { id: id.into(), count: 1, components: None };
    let (stone, chest) = (plain("minecraft:stone"), plain("minecraft:chest"));
    let nothing = || json!({"items": {"size": 0}});
    assert!(!is(&p, &stone, "minecraft:container", nothing()));
    assert!(is(&p, &chest, "minecraft:container", nothing()), "a chest holds nothing");
    assert!(!is(&p, &stone, "minecraft:bundle_contents", nothing()));
    assert!(!is(&p, &stone, "minecraft:stored_enchantments", json!([])));
    assert!(is(&p, &stone, "minecraft:enchantments", json!([])), "every item has a list of enchantments");
    assert!(is(&p, &plain("minecraft:enchanted_book"), "minecraft:stored_enchantments", json!([])));
}

// ---------- Environment attributes ----------

/// The value of an environment attribute, in a table and in a predicate: that of the dimension, of
/// the biome, of the time of day and of the weather. Fails on the code before: always 0, and the
/// condition always false.
#[test]
fn environment_attributes_in_tables_and_predicates() {
    let mut p = world("m22-attributes");
    let hatch = |p: &Probe, test: Value| {
        let value = json!({"type": "minecraft:environment_attribute", "attribute": "minecraft:gameplay/turtle_egg_hatch_chance"});
        holds(p, &json!({"type": "minecraft:float_value_check", "value": value, "test": test}))
    };
    let is = |p: &Probe, name: &str, value: Value| {
        holds(p, &json!({"type": "minecraft:environment_attribute_check", "attribute": name, "value": value}))
    };
    let time = |p: &mut Probe, t: i64| {
        run(p, &format!("time set {t}"));
    };
    time(&mut p, 6000);
    assert!(hatch(&p, json!({"min": 0.0019, "max": 0.0021})), "at noon");
    assert!(is(&p, "minecraft:gameplay/villager_activity", json!("minecraft:work")));
    assert!(is(&p, "gameplay/baby_villager_activity", json!("idle")), "the namespace may be left out");
    assert!(is(&p, "minecraft:gameplay/eyeblossom_open", json!(false)));
    assert!(is(&p, "minecraft:gameplay/eyeblossom_open", json!(0)), "written in a command");
    assert!(is(&p, "minecraft:gameplay/sky_light_level", json!(15.0)));
    assert!(is(&p, "minecraft:gameplay/bees_stay_in_hive", json!(false)));
    let entry = json!([{"type": "minecraft:item", "name": "minecraft:bone", "modifier": {"type": "minecraft:set_count",
        "count": {"type": "minecraft:from_float", "input": {"type": "minecraft:environment_attribute",
            "attribute": "minecraft:gameplay/sky_light_level"}}}}]);
    assert_eq!(count(&drawn(&mut p, None, &entry), "minecraft:bone"), 15, "in a table");
    time(&mut p, 18000);
    assert!(is(&p, "minecraft:gameplay/sky_light_level", json!(4.0)), "at midnight");
    assert!(is(&p, "minecraft:gameplay/bees_stay_in_hive", json!(true)));
    assert!(is(&p, "minecraft:gameplay/eyeblossom_open", json!(true)));
    assert!(is(&p, "minecraft:gameplay/villager_activity", json!("minecraft:rest")));
    time(&mut p, 21100);
    assert!(hatch(&p, json!({"min": 0.99})), "before dawn");

    // The rain keeps the bees in and dims the sky.
    time(&mut p, 6000);
    (p.s.life.weather.raining, p.s.life.weather.rain_level) = (true, 1.0);
    assert!(is(&p, "minecraft:gameplay/bees_stay_in_hive", json!(true)), "in the rain");
    assert!(!is(&p, "minecraft:gameplay/sky_light_level", json!(15.0)), "dimmed by the rain");

    // The biome under the player and the dimension it is in.
    assert!(is(&p, "minecraft:gameplay/piglins_zombify", json!(true)));
    assert!(is(&p, "minecraft:gameplay/snow_golem_melts", json!(false)));
    run(&mut p, "fillbiome -4 -64 -4 4 -50 4 minecraft:desert");
    assert!(is(&p, "minecraft:gameplay/snow_golem_melts", json!(true)), "in the desert");
    for (dimension, want) in [("minecraft:overworld", true), ("minecraft:the_nether", false)] {
        let src = p.s.server_source();
        // `true` written in a command is a byte.
        let zombify = "{type:\"minecraft:environment_attribute_check\",\
            attribute:\"minecraft:gameplay/piglins_zombify\",value:true}";
        let test = format!("execute in {dimension} positioned 0 60 0 if predicate {zombify}");
        assert_eq!(p.s.perform(src, &test).0, want, "{dimension}");
    }
    let away = json!({"type": "minecraft:environment_attribute_check", "attribute": "minecraft:gameplay/snow_golem_melts", "value": true});
    assert!(!p.s.p_condition(&away, &Ctx::default()), "without a place: the default value");
}

/// A creature seated in a floating boat is out of the water, like a player; at the same place
/// without the boat it is in the water. Its own fluid pass and the predicate agree.
/// Fails on the code before: the whole box of the creature was measured.
#[test]
fn a_creature_in_a_floating_boat_is_dry() {
    let mut p = world("m22-boat-rider");
    p.run("fill 5 -61 5 7 -61 7 minecraft:water");
    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    let mut boat = Cart::new(CKind::Boat(oak), 9000, [6.5, -60.55, 6.5]);
    boat.boat.float.status = rc_physics::mounts::Status::InWater;
    p.s.cart_push(Box::new(boat));
    let zombie = mob(&mut p, Kind::Zombie, |m| m.set_pos([6.5, -60.36, 6.5]));
    let wet = |p: &mut Probe, vehicle: Option<i32>| {
        let i = p.s.mob_index(zombie).expect("zombie");
        let mut m = p.s.mobs.list.take(i).expect("zombie");
        m.mount.vehicle = vehicle;
        m.fall_distance = 2.0;
        m.on_ground = false;
        p.s.mob_fluids(&mut m);
        p.s.mob_falls(&mut m, 0.0);
        let forgotten = m.fall_distance == 0.0;
        p.s.mobs.list.put(i, m);
        let wet = entity_is(p, E::Mob(zombie), json!({"minecraft:flags": {"is_in_water": true}}));
        assert_eq!(forgotten, wet, "water forgets the fall");
        wet
    };
    assert!(wet(&mut p, None), "swimming at this place");
    assert!(!wet(&mut p, Some(9000)), "dry in the boat");
    p.s.cart_mut(9000).expect("boat").boat.float.status = rc_physics::mounts::Status::UnderWater;
    assert!(wet(&mut p, Some(9000)), "a boat under water keeps nobody dry");
}

/// A change of the kept state of a guest.
type Change<'a> = &'a dyn Fn(&mut crate::lan::ctx::PlayerCtx);

/// What a predicate reads of another player of the local network who is not installed: its flags,
/// effects, movement, fall, slots, vehicle and player data. Fails on the code before: all of them
/// came from its kept compound, or from nothing.
#[test]
fn a_guest_is_read_like_the_player() {
    let mut p = world("m22-guest");
    p.run("fill 5 -61 5 7 -61 7 minecraft:water");
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [2.5, -60.0, 2.5]);
    let ctx = |p: &mut Probe, f: Change<'_>| {
        let lan = p.s.lan.as_mut().expect("open world");
        f(lan.guests[0].ctx.as_mut().expect("guest state"));
    };
    let g = E::OtherPlayer(p.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_ref()).expect("guest state").player_id);
    let flag = |p: &Probe, f: &str| entity_is(p, g, json!({"minecraft:flags": {f: true}}));

    ctx(&mut p, &|c| {
        c.on_ground = false;
        c.vit.pose_room.last = crate::mobs::PlayerPose::Standing;
    });
    let flags = ["on_ground", "on_fire", "sneaking", "sprinting", "swimming", "flying", "fall_flying", "in_water"];
    for f in flags {
        assert!(!flag(&p, &format!("is_{f}")), "is_{f} at rest");
    }
    let set: [(&str, Change<'_>); 8] = [
        ("is_on_ground", &|c| c.on_ground = true),
        ("is_on_fire", &|c| c.vit.fire = 20),
        ("is_sneaking", &|c| c.vit.pose_room.last = crate::mobs::PlayerPose::Crouching),
        ("is_sprinting", &|c| c.vit.sprinting = true),
        ("is_swimming", &|c| c.swimming = true),
        ("is_flying", &|c| c.flying = true),
        ("is_fall_flying", &|c| c.proj_player.fall_flying = true),
        ("is_in_water", &|c| c.pos = [6.5, -60.5, 6.5]),
    ];
    for (f, change) in set {
        ctx(&mut p, change);
        assert!(flag(&p, f), "{f}");
    }

    ctx(&mut p, &|c| {
        c.pos = [2.5, -60.0, 2.5];
        c.vit.fall = 3.0;
        c.vit.xp_level = 7;
        c.game_mode = 2;
        c.proj_player.known_move = [0.0, 0.0, 1.0];
        c.slots[9] = Some(with("minecraft:bone", "minecraft:max_stack_size", Nbt::Int(1)));
        c.pcart.vehicle = Some(9000);
    });
    p.s.cart_push(Box::new(Cart::new(CKind::Rideable, 9000, [2.5, -60.0, 2.5])));
    assert!(entity_is(&p, g, json!({"minecraft:vehicle": {"minecraft:entity_type": "minecraft:minecart"}})));
    ctx(&mut p, &|c| c.pcart.vehicle = None);
    assert!(entity_is(&p, g, json!({"minecraft:movement": {"fall_distance": {"min": 2.5, "max": 3.5}}})));
    assert!(entity_is(&p, g, json!({"minecraft:movement": {"horizontal_speed": {"min": 19.0}}})));
    assert!(entity_is(&p, g, json!({"minecraft:slots": {"container.9": {"items": "minecraft:bone"}}})));
    assert!(entity_is(&p, g, json!({"minecraft:stepping_on": {"block": {"blocks": "minecraft:grass_block"}}})));
    let player = |v: Value| json!({"minecraft:type_specific/player": v});
    assert!(entity_is(&p, g, player(json!({"level": 7, "gamemode": ["adventure"]}))));
    assert!(!entity_is(&p, g, player(json!({"level": 8}))));
    assert!(!entity_is(&p, E::Player, player(json!({"level": 7}))), "the installed player keeps its own");

    let slow = json!({"minecraft:effects": {"minecraft:slowness": {"amplitude": 2}}});
    assert!(!entity_is(&p, g, slow.clone()));
    p.s.as_guest(0, |s| s.add_effect(crate::effects::Inst::new("minecraft:slowness", 200, 2)));
    assert!(entity_is(&p, g, slow));
}

/// A guest hit by the arrow of the host counts for the host's criterion as it stands when hit:
/// crouching, then sprinting. Fails on the code before: neither flag was ever seen.
#[test]
fn a_criterion_sees_how_the_struck_guest_moves() {
    let (p, dir) = new_world("m22-struck-guest");
    let data = p.s.data.clone();
    drop(p);
    let struck = |flag: &str| {
        let who = json!([{"condition": "minecraft:entity_properties", "type": "minecraft:entity_properties",
            "entity": "this", "predicate": {"minecraft:flags": {flag: true}}}]);
        json!({"trigger": "minecraft:player_hurt_entity", "conditions": {"entity": who}})
    };
    let advancement = json!({"criteria": {"crouched": struck("is_sneaking"), "ran": struck("is_sprinting")}});
    let pack = dir.join("datapacks").join("t");
    std::fs::create_dir_all(pack.join("data/t/advancement")).expect("pack folder");
    let meta = r#"{"pack":{"description":"t","pack_format":129,"min_format":129,"max_format":129}}"#;
    std::fs::write(pack.join("pack.mcmeta"), meta).expect("pack file");
    std::fs::write(pack.join("data/t/advancement/struck.json"), advancement.to_string()).expect("pack file");
    let mut p = crate::tests_g3f13::reopen(&dir, data);
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    let mut hit = |pose: crate::mobs::PlayerPose, sprinting: bool| {
        let c = p.s.lan.as_mut().expect("open world").guests[0].ctx.as_mut().expect("guest state");
        (c.vit.pose_room.last, c.vit.sprinting) = (pose, sprinting);
        (c.vit.health, c.vit.cooldown) = (20.0, 0);
        let guest = c.player_id;
        let item = Stack { id: "minecraft:arrow".into(), count: 1, components: None };
        let mut arrow = Proj::new(PKind::Arrow, 900_951, [2.5, -59.0, 0.5], item);
        arrow.owner = Some(p.s.uuid);
        arrow.damage = 2.0;
        arrow.vel = [1.0, 0.0, 0.0];
        p.s.proj_hit_entity(&mut arrow, EntityHit { ent: Target::OtherPlayer(guest), loc: [3.5, -59.0, 0.5] });
        let health = p.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_ref()).expect("guest state").vit.health;
        assert!(health < 20.0, "setup: the guest is hurt");
        let a = *p.s.prog.tree.index.get("t:struck").expect("advancement of the pack");
        let done = |name: &str| {
            let c = p.s.prog.tree.list[a].criteria.iter().position(|c| c.name == name).expect("criterion");
            p.s.prog.crit_done(a, c)
        };
        (done("crouched"), done("ran"))
    };
    assert_eq!(hit(crate::mobs::PlayerPose::Standing, false), (false, false), "standing still");
    assert_eq!(hit(crate::mobs::PlayerPose::Crouching, false), (true, false), "crouching");
    assert_eq!(hit(crate::mobs::PlayerPose::Standing, true), (true, true), "sprinting");
}

/// A small armor stand counts as a baby.
#[test]
fn a_small_armor_stand_is_a_baby() {
    let mut p = world("m22-small-stand");
    for (nbt, baby) in [("{Small:1b}", true), ("{}", false)] {
        run(&mut p, &format!("summon minecraft:armor_stand 5.5 -60 5.5 {nbt}"));
        let stand = p.s.all_ents().into_iter().rfind(|e| p.s.ent_type(*e) == "minecraft:armor_stand").expect("stand");
        assert_eq!(entity_is(&p, stand, json!({"minecraft:flags": {"is_baby": true}})), baby, "{nbt}");
    }
}
