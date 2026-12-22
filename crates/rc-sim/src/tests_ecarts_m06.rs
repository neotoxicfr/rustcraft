//! Items on the ground, selectors and entity data: what a command sees of an entity that keeps no
//! compound of its own, what an entity keeps of its compound, and what the clients are told when
//! `/data` changes it.

use std::collections::BTreeMap;

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;
use serde_json::json;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::nbtio;
use crate::other_dimension_send_tests::{new_world, open_world, run};
use crate::player::Stack;
use crate::projectiles::physics::{EntityHit, Target};
use crate::projectiles::{PKind, Proj};
use crate::tests_g3f13::finish;

/// The result of command `text`, which must succeed.
fn result(p: &mut Probe, text: &str) -> i32 {
    let src = p.s.server_source();
    let (ok, n) = p.s.perform(src, text);
    assert!(ok, "command refused: {text}");
    n
}

/// How many entities `selector` finds.
fn count(p: &mut Probe, selector: &str) -> i32 {
    let src = p.s.server_source();
    p.s.perform(src, &format!("execute if entity {selector}")).1
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// The entity events of `evs`, in order.
fn entity_events(evs: Vec<Event>) -> Vec<EntityEvent> {
    evs.into_iter()
        .filter_map(|e| match e {
            Event::Entity(e) => Some(e),
            _ => None,
        })
        .collect()
}

/// The data sent for entity `id` by command `text`.
fn data_sent(p: &mut Probe, id: i32, text: &str) -> Vec<(u8, Meta)> {
    entity_events(run(p, text))
        .into_iter()
        .filter_map(|e| match e {
            EntityEvent::Data { id: i, values } if i == id => Some(values),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Identifier of the only entity of type `ty` kept as a compound.
fn kept_id(p: &Probe, ty: &str) -> i32 {
    let of_type = |n: &Nbt| n.get("id").and_then(Nbt::as_str) == Some(ty);
    p.s.entities.values().flatten().find(|(_, n)| of_type(n)).expect("entity kept as a compound").0
}

fn stone(count: i32) -> Stack {
    Stack { id: "minecraft:stone".into(), count, components: None }
}

const UUID: u128 = 1 << 96 | 2 << 64 | 3 << 32 | 4;

/// An item on the ground carries its name, its tags, its UUID, its silence and its weightlessness;
/// `/data` leaves the UUID alone, and all of it (its scores too) is there again once the world was
/// closed.
#[test]
fn ground_items_keep_what_every_entity_has() {
    let (mut p, dir) = new_world("m06-item-kept");
    run(&mut p, "scoreboard objectives add o dummy");
    run(
        &mut p,
        "summon item 8.5 -55 8.5 {Item:{id:\"minecraft:stone\",count:3},Tags:[\"a\"],CustomName:\"Bob\",Silent:1b,NoGravity:1b,UUID:[I;1,2,3,4]}",
    );
    let id = p.s.life.drops[0].id;
    assert_eq!(p.s.ent_uuid(E::Item(id)), UUID, "UUID of the compound");
    assert_eq!(count(&mut p, "@e[type=item,tag=a,name=Bob,nbt={Silent:1b,NoGravity:1b}]"), 1, "summoned");
    run(&mut p, "scoreboard players set @e[tag=a] o 5");
    result(&mut p, "data merge entity @e[tag=a,limit=1] {UUID:[I;9,9,9,9],Tags:[\"a\",\"b\"]}");
    assert_eq!(p.s.ent_uuid(E::Item(id)), UUID, "/data changed the UUID");
    ticks(&mut p, 5);
    assert_eq!(p.s.life.drops[0].pos[1], -55.0, "a weightless item fell");
    p.s.save(true);
    drop(p);
    let mut p = open_world(&dir);
    assert_eq!(count(&mut p, "@e[type=item,tag=b,name=Bob,scores={o=5},nbt={Silent:1b,NoGravity:1b}]"), 1, "read back");
    let id = p.s.life.drops[0].id;
    assert_eq!(p.s.ent_uuid(E::Item(id)), UUID, "UUID read back");
    finish(p, dir);
}

/// Projectiles, primed TNT, falling blocks and effect clouds are found by the selectors, with the
/// tags and the name of their compound, and `kill` removes them for the clients too.
#[test]
fn selectors_find_projectiles_tnt_falling_blocks_and_clouds() {
    let (mut p, dir) = new_world("m06-selectors");
    // The client holds the chunk they are in.
    p.s.sent.insert((0, 0));
    for (ty, own) in [
        ("arrow", ""),
        ("snowball", ""),
        ("shulker_bullet", ""),
        ("area_effect_cloud", ",Duration:200,Radius:1f"),
        ("tnt", ",fuse:200"),
        ("falling_block", ",Time:1,BlockState:{Name:\"minecraft:sand\"}"),
    ] {
        run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{NoGravity:1b,Tags:[\"x\"],CustomName:\"Bob\"{own}}}"));
        assert_eq!(count(&mut p, &format!("@e[type={ty},tag=x,name=Bob,x=8,y=-51,z=8,distance=..3]")), 1, "{ty} not found");
        // The clients are shown a projectile and a falling block at their first tick.
        ticks(&mut p, 1);
        run(&mut p, "tag @e[tag=x] add y");
        assert_eq!(count(&mut p, "@e[tag=x,tag=y]"), 1, "{ty}: tag added");
        let src = p.s.server_source();
        let killed = p.s.perform(src, "kill @e[tag=y]");
        assert_eq!(killed, (true, 1), "{ty}: kill");
        ticks(&mut p, 1);
        let gone = entity_events(p.take_events()).iter().any(|e| matches!(e, EntityEvent::Remove(l) if l.len() == 1));
        assert!(gone, "{ty}: its removal was not sent");
        assert_eq!(count(&mut p, "@e[tag=x]"), 0, "{ty}: still there");
    }
    finish(p, dir);
}

/// A primed TNT keeps the common fields of its compound; a falling anvil that is silent lands
/// without the anvil event, another one with it.
#[test]
fn falling_blocks_and_tnt_keep_their_common_fields() {
    let (mut p, dir) = new_world("m06-sims");
    run(&mut p, "summon tnt 8.5 -50 8.5 {fuse:100,NoGravity:1b,Tags:[\"t\"],CustomName:\"Boum\",Invulnerable:1b,UUID:[I;1,2,3,4]}");
    ticks(&mut p, 3);
    assert_eq!(count(&mut p, "@e[type=tnt,tag=t,name=Boum,nbt={NoGravity:1b,Invulnerable:1b,UUID:[I;1,2,3,4]}]"), 1);
    assert_eq!(result(&mut p, "data get entity @e[tag=t,limit=1] Pos[1]"), -50, "a weightless TNT fell");
    let landing = |p: &mut Probe, silent: &str| {
        run(p, &format!("summon falling_block 8.5 -58 8.5 {{Time:1,BlockState:{{Name:\"minecraft:anvil\"}}{silent}}}"));
        let mut heard = false;
        for _ in 0..40 {
            ticks(p, 1);
            heard |= p.take_events().iter().any(|e| matches!(e, Event::LevelEvent { kind: 1031, .. }));
        }
        run(p, "setblock 8 -60 8 minecraft:air");
        heard
    };
    assert!(landing(&mut p, ""), "an anvil lands with its event");
    assert!(!landing(&mut p, ",Silent:1b"), "a silent anvil was heard");
    finish(p, dir);
}

/// A destroyed entity leaves the scoreboard, whatever its family.
#[test]
fn destroyed_entities_of_every_family_leave_the_scoreboard() {
    let (mut p, dir) = new_world("m06-scores");
    run(&mut p, "scoreboard objectives add o dummy");
    for ty in [
        "minecart",
        "chest_minecart",
        "end_crystal",
        "area_effect_cloud",
        "arrow",
        "tnt",
        "falling_block",
        "armor_stand",
        "item_frame",
        "block_display",
        "item",
        "experience_orb",
    ] {
        let own = if ty == "item" { ",Item:{id:\"minecraft:stone\",count:1}" } else { ",Duration:200,Value:1s,fuse:200" };
        run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{NoGravity:1b,Tags:[\"z\"]{own}}}"));
        run(&mut p, "scoreboard players set @e[tag=z] o 1");
        assert!(p.s.cmd.scores.has_entries(), "{ty}: score kept");
        run(&mut p, "kill @e[tag=z]");
        ticks(&mut p, 1);
        assert!(!p.s.cmd.scores.has_entries(), "{ty}: still on the scoreboard");
    }
    finish(p, dir);
}

/// The key `Team` of a compound puts the entity in that team, for every family; it is not written
/// back, so that an entity taken out of its team is not in it again once the world was closed.
#[test]
fn the_team_of_a_compound_is_joined_once() {
    let (mut p, dir) = new_world("m06-team");
    run(&mut p, "team add red");
    let types = ["pig", "minecart", "armor_stand", "tnt", "arrow", "block_display", "end_crystal", "area_effect_cloud"];
    for ty in types {
        run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{NoGravity:1b,Team:\"red\",Tags:[\"k\"],Duration:200,fuse:200}}"));
        assert_eq!(count(&mut p, &format!("@e[type={ty},team=red]")), 1, "{ty}: team not joined");
        assert_eq!(count(&mut p, &format!("@e[type={ty},nbt={{Team:\"red\"}}]")), 0, "{ty}: Team kept in its data");
    }
    run(&mut p, "summon pig 8.5 -50 8.5 {NoGravity:1b,Tags:[\"late\"],Passengers:[{id:\"minecraft:chicken\",Team:\"red\"}]}");
    assert_eq!(count(&mut p, "@e[type=chicken,team=red]"), 1, "passenger");
    result(&mut p, "data merge entity @e[tag=late,limit=1] {Team:\"red\"}");
    assert_eq!(count(&mut p, "@e[tag=late,team=red]"), 1, "/data");
    run(&mut p, "team leave @e[type=pig]");
    p.s.save(true);
    drop(p);
    let mut p = open_world(&dir);
    assert_eq!(count(&mut p, "@e[type=pig,team=red]"), 0, "back in a team they left");
    finish(p, dir);
}

/// Lists of numbers of an entity: any numeric types, the first ones of a longer list; `None` as
/// soon as one of the needed ones is missing.
#[test]
fn number_lists_take_any_number() {
    let list = |v: Vec<Nbt>| nbtio::f64s::<3>(Some(&Nbt::List(v)));
    let text = || Nbt::String("a".into());
    assert_eq!(list(vec![Nbt::Int(1), Nbt::Double(0.5), Nbt::Byte(2)]), Some([1.0, 0.5, 2.0]));
    assert_eq!(list((1..=4).map(Nbt::Int).collect()), Some([1.0, 2.0, 3.0]), "longer list");
    assert_eq!(list(vec![Nbt::Int(1), text(), Nbt::Int(2), Nbt::Int(3)]), Some([1.0, 2.0, 3.0]), "a text in it");
    assert_eq!(list(vec![Nbt::Int(1), text(), Nbt::Int(2)]), None, "too short");
    assert_eq!(nbtio::f64s::<3>(Some(&Nbt::IntArray(vec![0, 1, 0]))), Some([0.0, 1.0, 0.0]), "array of integers");
}

/// `Motion`, `Rotation` and `Pos` written with integers are read, `/summon` and spawners alike.
#[test]
fn motions_rotations_and_positions_written_in_integers_are_read() {
    let (mut p, dir) = new_world("m06-integers");
    run(&mut p, "summon tnt 8.5 -55 8.5 {fuse:100,Motion:[0,1,0]}");
    ticks(&mut p, 1);
    assert!(p.s.bs.entities.list[0].pos[1] > -54.5, "the motion was not read");
    run(&mut p, "summon pig 8.5 -60 8.5 {NoAI:1b,Rotation:[90,0]}");
    run(&mut p, "summon minecart 10.5 -60 8.5 {Rotation:[90,0]}");
    for ty in ["pig", "minecart"] {
        assert_eq!(result(&mut p, &format!("data get entity @e[type={ty},limit=1] Rotation[0]")), 90, "{ty}");
    }
    run(
        &mut p,
        "setblock 4 -60 4 minecraft:spawner{Delay:0s,SpawnCount:1s,SpawnData:{entity:{id:\"minecraft:armor_stand\",Pos:[8,-55,4]}}}",
    );
    ticks(&mut p, 2);
    assert_eq!(count(&mut p, "@e[type=armor_stand,x=8,y=-55,z=4,distance=..1]"), 1, "spawner position");
    finish(p, dir);
}

/// A display moved or turned by `/data` is placed for the clients, before its data.
#[test]
fn data_moves_a_display_for_the_clients() {
    let (mut p, dir) = new_world("m06-display");
    run(&mut p, "summon block_display 8 -60 8 {Tags:[\"d\"],block_state:{Name:\"minecraft:stone\"}}");
    let evs = entity_events(run(&mut p, "data merge entity @e[tag=d,limit=1] {Rotation:[45f,10f],Glowing:1b}"));
    let moved = evs.iter().position(|e| matches!(e, EntityEvent::Teleport(t) if (t.yaw, t.pitch) == (45.0, 10.0)));
    let data = evs.iter().position(|e| matches!(e, EntityEvent::Data { .. }));
    assert!(moved.is_some() && moved < data, "turned, then its data: {evs:?}");
    let evs = entity_events(run(&mut p, "data merge entity @e[tag=d,limit=1] {Pos:[9d,-60d,8d]}"));
    assert!(evs.iter().any(|e| matches!(e, EntityEvent::Teleport(t) if t.pos == [9.0, -60.0, 8.0])), "moved: {evs:?}");
    // Nothing moved: nothing told.
    let evs = entity_events(run(&mut p, "data merge entity @e[tag=d,limit=1] {Glowing:0b}"));
    assert!(evs.iter().all(|e| !matches!(e, EntityEvent::Teleport(_))), "told for nothing: {evs:?}");
    finish(p, dir);
}

/// A key taken out of a compound by `/data` brings the clients back to the default, and nothing
/// else is sent.
#[test]
fn a_removed_key_sends_the_default() {
    let (mut p, dir) = new_world("m06-defaults");
    run(
        &mut p,
        "summon armor_stand 8 -60 8 {Tags:[\"s\"],Glowing:1b,Small:1b,Silent:1b,CustomName:\"Bob\",Pose:{Head:[10f,0f,0f]},equipment:{head:{id:\"minecraft:stone\",count:1}}}",
    );
    let id = kept_id(&p, "minecraft:armor_stand");
    let mut removed = |key: &str| data_sent(&mut p, id, &format!("data remove entity @e[tag=s,limit=1] {key}"));
    assert_eq!(removed("Glowing"), [(0, Meta::Byte(0))]);
    assert_eq!(removed("Small"), [(15, Meta::Byte(0))]);
    assert_eq!(removed("Silent"), [(4, Meta::Bool(false))]);
    assert_eq!(removed("CustomName"), [(2, Meta::Text(None))]);
    assert_eq!(removed("Pose"), [], "without its key, a stand keeps its angles");
    let evs = entity_events(run(&mut p, "data remove entity @e[tag=s,limit=1] equipment.head"));
    let bare = evs.iter().any(|e| matches!(e, EntityEvent::Equipment { slots, .. } if slots[..] == [(5, None)]));
    assert!(bare, "the helmet stays on the clients: {evs:?}");
    // A frame emptied.
    run(&mut p, "setblock 12 -59 9 minecraft:stone");
    run(&mut p, "summon item_frame 12 -59 8 {Facing:2b,Tags:[\"f\"],ItemRotation:3b,Item:{id:\"minecraft:stone\",count:1}}");
    let id = kept_id(&p, "minecraft:item_frame");
    assert_eq!(data_sent(&mut p, id, "data remove entity @e[tag=f,limit=1] Item"), [(9, Meta::Item(None))]);
    assert_eq!(data_sent(&mut p, id, "data remove entity @e[tag=f,limit=1] ItemRotation"), [(10, Meta::Int(0))]);
    finish(p, dir);
}

/// The surplus of `/give` and of a reward is for the player it was given to: another player walks
/// over it, and piles reserved for different players stay apart. The mark is saved.
#[test]
fn the_surplus_of_a_gift_is_reserved() {
    let (mut p, dir) = new_world("m06-reserved");
    for s in &mut p.s.slots[9..45] {
        *s = Some(stone(64));
    }
    run(&mut p, "give S3 minecraft:dirt 1");
    let me = p.s.uuid;
    let given = p.s.life.drops.iter().position(|d| d.stack.id == "minecraft:dirt").expect("surplus on the ground");
    assert_eq!((p.s.life.drops[given].kept.reserved_for, p.s.life.drops[given].pickup_delay), (Some(me), 0));
    // Under a guest's feet, the host away.
    let at = [8.5, -60.0, 8.5];
    p.s.life.drops[given].pos = at;
    let _link = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", at);
    p.s.as_guest(0, |s| s.pick_up_touched_drops());
    assert_eq!(p.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:dirt").count(), 1, "taken by another player");
    // Saved, and read back.
    let saved = p.s.ent_nbt(E::Item(p.s.life.drops[given].id));
    assert_eq!(nbtio::uuid(saved.get("Owner")), Some(me));
    // Two equal piles for two players.
    run(&mut p, "kill @e[type=item]");
    ticks(&mut p, 1);
    for owner in ["1,2,3,4", "5,6,7,8"] {
        run(&mut p, &format!("summon item 12.5 -60 12.5 {{Item:{{id:\"minecraft:dirt\",count:1}},PickupDelay:32767s,Owner:[I;{owner}]}}"));
    }
    ticks(&mut p, 45);
    assert_eq!(count(&mut p, "@e[type=item]"), 2, "piles of two players merged");
    finish(p, dir);
}

/// The criterion `effects_changed` sees who gave the effect: the shooter of an arrow, or the arrow
/// when nobody shot it; the entity running `/effect give`.
#[test]
fn effects_changed_sees_the_shooter_or_the_projectile() {
    let (mut p, dir) = new_world("m06-effect-source");
    let from = |ty: &str| {
        let conditions = json!({ "source": { "minecraft:entity_type": ty } });
        json!({ "criteria": { "c": { "trigger": "minecraft:effects_changed", "conditions": conditions } } })
    };
    let types = ["skeleton", "arrow", "wither_skull", "area_effect_cloud", "pig"];
    let raw: BTreeMap<_, _> = types.iter().map(|t| (format!("test:{t}"), from(&format!("minecraft:{t}")))).collect();
    p.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    let done = |p: &Probe| -> Vec<&str> {
        let tree = &p.s.prog.tree;
        types.into_iter().filter(|t| p.s.prog.done(tree.index[&format!("test:{t}")])).collect()
    };
    let skeleton = p.s.new_mob(Kind::Skeleton, [8.5, -60.0, 8.5], 0.0);
    let shooter = skeleton.uuid;
    p.s.add_mob(skeleton);
    let potion = |name: &str| {
        let contents = Nbt::Compound(vec![("potion".into(), Nbt::String(format!("minecraft:{name}")))]);
        let components = Nbt::Compound(vec![("minecraft:potion_contents".into(), contents)]);
        Stack { id: "minecraft:tipped_arrow".into(), count: 1, components: Some(components) }
    };
    let shot = |p: &mut Probe, kind: PKind, item: Stack, owner: Option<u128>| {
        let id = p.s.proj_new_id();
        let mut pr = Proj::new(kind, id, p.s.pos, item);
        pr.owner = owner;
        pr.vel = [0.0, 0.0, 1.0];
        // The blows follow each other: no hurt cooldown between them.
        p.s.life.vit.cooldown = 0;
        p.s.life.vit.health = 20.0;
        let loc = p.s.pos;
        if kind == PKind::Arrow {
            p.s.proj_hit_entity(&mut pr, EntityHit { ent: Target::Living(Ent::Player), loc });
        } else {
            p.s.wither_skull_hit_entity(&pr, Ent::Player, None, (0.0, 1.0));
        }
    };
    shot(&mut p, PKind::Arrow, potion("poison"), Some(shooter));
    assert_eq!(done(&p), ["skeleton"], "arrow of a skeleton");
    shot(&mut p, PKind::Arrow, potion("slowness"), None);
    assert_eq!(done(&p), ["skeleton", "arrow"], "arrow nobody shot");
    shot(&mut p, PKind::WitherSkull, stone(1), None);
    assert_eq!(done(&p), ["skeleton", "arrow", "wither_skull"], "skull of no one");
    run(&mut p, "summon area_effect_cloud 0.5 -60 0.5 {Radius:3f,Duration:100,WaitTime:0,potion_contents:{potion:\"minecraft:swiftness\"}}");
    ticks(&mut p, 12);
    assert!(done(&p).contains(&"area_effect_cloud"), "effect cloud");
    run(&mut p, "summon pig 8.5 -60 8.5");
    run(&mut p, "execute as @e[type=pig,limit=1] run effect give S3 minecraft:haste 10");
    assert!(done(&p).contains(&"pig"), "/effect run by a pig");
    finish(p, dir);
}

/// The boss bars are listed (and sent to a player entering) in the order the game walks its table
/// of identifiers, not in the order they were made; a reopened world gives the same.
#[test]
fn boss_bars_follow_the_order_of_the_games_table() {
    let (mut p, dir) = new_world("m06-bars");
    for id in ["t:one", "t:two", "t:three", "t:four", "t:five"] {
        run(&mut p, &format!("bossbar add {id} \"{id}\""));
    }
    let order = |p: &Probe| p.s.cmd.bars.iter().map(|b| b.id.clone()).collect::<Vec<_>>();
    let want = ["t:four", "t:one", "t:two", "t:three", "t:five"];
    assert_eq!(order(&p), want);
    p.s.save(true);
    drop(p);
    let p = open_world(&dir);
    assert_eq!(order(&p), want, "read back");
    finish(p, dir);
}
