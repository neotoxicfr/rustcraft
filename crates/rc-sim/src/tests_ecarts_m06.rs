//! Items on the ground, selectors and entity data: what a command sees of an entity that keeps no
//! compound of its own, what an entity keeps of its compound, and what the clients are told when
//! `/data` changes it.

use std::collections::BTreeMap;

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;
use serde_json::json;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::nbtio;
use crate::other_dimension_send_tests::{new_world, open_world, run};
use crate::player::Stack;
use crate::projectiles::physics::{EntityHit, Hit, Target};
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
        result(&mut p, "data merge entity @e[tag=x,limit=1] {Silent:1b,Air:5s}");
        assert_eq!(count(&mut p, "@e[tag=x,name=Bob,nbt={Silent:1b,Air:5s}]"), 1, "{ty}: /data had no effect");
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
    let heard = |evs: Vec<Event>| evs.iter().filter(|e| matches!(e, Event::Sound(_))).count();
    assert_eq!(heard(run(&mut p, "data merge entity @e[tag=f,limit=1] {Glowing:1b}")), 1, "a frame puts its item in place");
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
    // The reward of an advancement, the inventory still full.
    run(&mut p, "kill @e[type=item]");
    ticks(&mut p, 1);
    let reward = json!({
        "criteria": { "c": { "trigger": "minecraft:impossible" } },
        "rewards": { "loot": ["minecraft:blocks/dirt"] },
    });
    let pack = dir.join("datapacks").join("reward");
    std::fs::create_dir_all(pack.join("data/test/advancement")).expect("pack folder");
    let meta = r#"{"pack":{"description":"reward","min_format":129,"max_format":129}}"#;
    std::fs::write(pack.join("pack.mcmeta"), meta).expect("pack");
    std::fs::write(pack.join("data/test/advancement/r.json"), reward.to_string()).expect("advancement");
    run(&mut p, "reload");
    run(&mut p, "advancement grant S3 only test:r");
    let dropped: Vec<_> = p.s.life.drops.iter().map(|d| (d.kept.reserved_for, d.pickup_delay)).collect();
    assert_eq!(dropped, [(Some(me), 0)], "reward");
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
    let types = ["skeleton", "arrow", "wither_skull", "shulker_bullet", "warden", "area_effect_cloud", "pig"];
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
        } else if kind == PKind::ShulkerBullet {
            p.s.proj_hit(&mut pr, Hit::Entity(EntityHit { ent: Target::Living(Ent::Player), loc }));
        } else {
            p.s.wither_skull_hit_entity(&mut pr, Ent::Player, None, (0.0, 1.0));
        }
    };
    shot(&mut p, PKind::Arrow, potion("poison"), Some(shooter));
    assert_eq!(done(&p), ["skeleton"], "arrow of a skeleton");
    shot(&mut p, PKind::Arrow, potion("slowness"), None);
    assert_eq!(done(&p), ["skeleton", "arrow"], "arrow nobody shot");
    shot(&mut p, PKind::WitherSkull, stone(1), None);
    assert_eq!(done(&p), ["skeleton", "arrow", "wither_skull"], "skull of no one");
    shot(&mut p, PKind::ShulkerBullet, stone(1), None);
    assert!(done(&p).contains(&"shulker_bullet"), "bullet of no one");
    let warden = p.s.new_mob(Kind::Warden, [8.5, -60.0, 8.5], 0.0);
    crate::mobs::recent::warden::apply_darkness_around(&mut p.s, warden.pos(), Some(&warden), 20.0);
    assert!(done(&p).contains(&"warden"), "darkness of a warden");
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

/// Ticks until no entity matches `selector` any more.
fn until_gone(p: &mut Probe, selector: &str) {
    for _ in 0..400 {
        if count(p, selector) == 0 {
            return;
        }
        ticks(p, 1);
    }
    panic!("{selector}: still there after 400 ticks");
}

/// Entity `@e[tag=z]` put on the scoreboard and in the team `red`.
fn enroll(p: &mut Probe, what: &str) {
    run(p, "scoreboard players set @e[tag=z] o 1");
    run(p, "team join red @e[tag=z]");
    assert!(p.s.cmd.scores.has_entries() && !red(p).is_empty(), "{what}: not on the scoreboard");
}

/// Members of the team `red`.
fn red(p: &Probe) -> &[String] {
    &p.s.cmd.scores.team("red").expect("team").players
}

fn off_the_scoreboard(p: &Probe, what: &str) {
    assert!(!p.s.cmd.scores.has_entries(), "{what}: still on the scoreboard");
    assert!(red(p).is_empty(), "{what}: still in its team: {:?}", red(p));
}

/// World with the objective `o` and the team `red`, the client holding the chunk of the entities.
fn scored_world(tag: &str) -> (Probe, std::path::PathBuf) {
    let (mut p, dir) = new_world(tag);
    p.s.sent.insert((0, 0));
    run(&mut p, "scoreboard objectives add o dummy");
    run(&mut p, "team add red");
    (p, dir)
}

/// The families no compound makes (or not a live one), as the game makes them.
const MADE: [&str; 4] = ["fishing_bobber", "llama_spit", "evoker_fangs", "ominous_item_spawner"];

fn make(p: &mut Probe, ty: &str) {
    let pos = [8.5, -50.0, 8.5];
    p.s.next_entity += 1;
    let id = p.s.next_entity;
    match ty {
        "fishing_bobber" => {
            let slot = 36 + p.s.held as usize;
            p.s.slots[slot] = Some(Stack { id: "minecraft:fishing_rod".into(), count: 1, components: None });
            assert!(p.s.fishing_rod_use(0), "bobber not cast");
        }
        "llama_spit" => {
            p.s.put_spit(-1, pos, [0.0; 3], 0, true);
        }
        "evoker_fangs" => {
            let fangs = crate::mobs::illagers::spells::Fangs::new(id, id as u128, pos, 0.0, 4, None);
            p.s.mobs.ill.fangs.push(fangs);
        }
        "ominous_item_spawner" => p.s.ominous_item_add(pos, stone(1)),
        _ => {
            run(p, &format!("summon {ty} 8.5 -50 8.5"));
        }
    }
    p.s.track_loose_entities(); // the fangs put straight in their list, shown to the clients
    assert_eq!(count(p, &format!("@e[type={ty}]")), 1, "{ty}: not found by its type");
    run(p, &format!("tag @e[type={ty}] add z"));
}

/// A minecart and a boat changed by `/data`: what every entity has (name, its display, glow,
/// silence, weightlessness, air) reaches the clients that already see the vehicle, and goes back to
/// its default for them when the key is taken out.
#[test]
fn data_on_a_vehicle_reaches_the_clients_that_see_it() {
    let (mut p, dir) = scored_world("m06-vehicle-data");
    for ty in ["minecart", "oak_boat"] {
        run(&mut p, &format!("summon {ty} 8.5 -60 8.5 {{Tags:[\"v\"]}}"));
        ticks(&mut p, 2);
        let _ = p.take_events();
        let id = p.s.carts.list.iter().flatten().last().expect("vehicle").id;
        // Sent at once, or with the vehicle's tracking on its next tick.
        let sent = |p: &mut Probe, text: &str| -> Vec<(u8, Meta)> {
            let mut evs = run(p, text);
            ticks(p, 1);
            evs.extend(p.take_events());
            let mut values: Vec<(u8, Meta)> = entity_events(evs)
                .into_iter()
                .filter_map(|e| match e {
                    EntityEvent::Data { id: i, values } if i == id => Some(values),
                    _ => None,
                })
                .flatten()
                .filter(|v| v.0 < 8)
                .collect();
            values.sort_by_key(|v| v.0);
            values
        };
        let all = "{CustomName:\"x\",CustomNameVisible:1b,Glowing:1b,Silent:1b,NoGravity:1b,Air:20s}";
        assert_eq!(
            sent(&mut p, &format!("data merge entity @e[tag=v,limit=1] {all}")),
            [
                (0, Meta::Byte(0x40)),
                (1, Meta::Int(20)),
                (2, Meta::Text(Some(Nbt::String("x".into())))),
                (3, Meta::Bool(true)),
                (4, Meta::Bool(true)),
                (5, Meta::Bool(true)),
            ],
            "{ty}: set"
        );
        assert_eq!(sent(&mut p, "data merge entity @e[tag=v,limit=1] {Invulnerable:1b}"), [], "{ty}: sent for nothing");
        for (key, default) in [
            ("Glowing", (0, Meta::Byte(0))),
            ("Air", (1, Meta::Int(300))),
            ("CustomName", (2, Meta::Text(None))),
            ("CustomNameVisible", (3, Meta::Bool(false))),
            ("Silent", (4, Meta::Bool(false))),
            ("NoGravity", (5, Meta::Bool(false))),
        ] {
            let got = sent(&mut p, &format!("data remove entity @e[tag=v,limit=1] {key}"));
            assert_eq!(got, [default], "{ty}: {key} removed");
        }
        run(&mut p, "kill @e[tag=v]");
        ticks(&mut p, 2);
    }
    finish(p, dir);
}

/// A lightning bolt reads what every entity does of its compound, tells it to the clients, and its
/// team holds nobody once it is over.
#[test]
fn a_summoned_lightning_bolt_reads_its_compound() {
    let (mut p, dir) = scored_world("m06-bolt");
    let evs = entity_events(run(
        &mut p,
        "summon lightning_bolt 8.5 -60 8.5 {Tags:[\"z\"],Silent:1b,CustomName:\"y\",Team:\"red\",Rotation:[90f,0f],UUID:[I;1,2,3,4]}",
    ));
    let add = evs.iter().find_map(|e| match e {
        EntityEvent::Add(a) => Some((a.uuid, a.yaw)),
        _ => None,
    });
    assert_eq!(add, Some((UUID, 90.0)));
    let told = |v: &(u8, Meta)| evs.iter().any(|e| matches!(e, EntityEvent::Data { values, .. } if values.contains(v)));
    assert!(told(&(4, Meta::Bool(true))) && told(&(2, Meta::Text(Some(Nbt::String("y".into()))))), "{evs:?}");
    assert_eq!(count(&mut p, "@e[type=lightning_bolt,tag=z,name=y,team=red,nbt={Silent:1b,UUID:[I;1,2,3,4]}]"), 1);
    assert_eq!(red(&p), [nbtio::uuid_text(UUID)]);
    enroll(&mut p, "lightning bolt");
    until_gone(&mut p, "@e[type=lightning_bolt]");
    off_the_scoreboard(&p, "lightning bolt");
    finish(p, dir);
}

/// Where the clients are told, at once, that entities went.
fn moves(evs: &[EntityEvent]) -> Vec<[f64; 3]> {
    let to = |e: &EntityEvent| match e {
        EntityEvent::Teleport(t) => Some(t.pos),
        _ => None,
    };
    evs.iter().filter_map(to).collect()
}

/// `/tp` and `/spreadplayers` show the clients the move of what they simulate themselves and of
/// what has no regular updates, in the command itself, with the velocity kept on the relative axes
/// only; `/rotate` sends nothing by itself, nor does a teleport of what no client was shown.
#[test]
fn a_command_teleport_is_shown_at_once() {
    let (mut p, dir) = new_world("m06-tp-shown");
    p.s.sent.insert((0, 0));
    for (ty, own) in [
        ("end_crystal", ""),
        ("area_effect_cloud", ",Duration:200,Radius:1f"),
        ("tnt", ",fuse:200"),
        ("falling_block", ",Time:1,BlockState:{Name:\"minecraft:sand\"}"),
        ("arrow", ""),
        ("snowball", ""),
        ("item", ",Item:{id:\"minecraft:stone\",count:1}"),
        ("experience_orb", ",Value:1s"),
    ] {
        run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{NoGravity:1b,Tags:[\"z\"]{own}}}"));
        ticks(&mut p, 1);
        run(&mut p, "data merge entity @e[tag=z,limit=1] {Motion:[0.25,0.5,0.125]}");
        let evs = entity_events(run(&mut p, "tp @e[tag=z] 10.5 -50 8.5 45 10"));
        assert_eq!(moves(&evs), [[10.5, -50.0, 8.5]], "{ty}: /tp");
        run(&mut p, "data merge entity @e[tag=z,limit=1] {Motion:[0.25,0.5,0.125]}");
        let evs = entity_events(run(&mut p, "execute as @e[tag=z] at @s run tp @s ~1 -50 8.5"));
        let vel = evs.iter().find_map(|e| match e {
            EntityEvent::Teleport(t) => Some((t.pos, t.velocity)),
            _ => None,
        });
        assert_eq!(vel, Some(([11.5, -50.0, 8.5], [0.25, 0.0, 0.0])), "{ty}: velocity of a relative axis");
        let evs = entity_events(run(&mut p, "rotate @e[tag=z,limit=1] 30 0"));
        assert!(moves(&evs).is_empty(), "{ty}: /rotate");
        let evs = entity_events(run(&mut p, "spreadplayers 8 8 0 1 false @e[tag=z]"));
        assert_eq!(moves(&evs).len(), 1, "{ty}: /spreadplayers");
        run(&mut p, "kill @e[tag=z]");
        ticks(&mut p, 1);
        p.take_events();
    }
    // A chunk the client does not hold.
    p.s.sent.clear();
    for (ty, own) in [("end_crystal", ""), ("arrow", "NoGravity:1b,")] {
        run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{{own}Tags:[\"z\"]}}"));
        ticks(&mut p, 1);
        let evs = entity_events(run(&mut p, "tp @e[tag=z] 10.5 -50 8.5"));
        assert!(moves(&evs).is_empty(), "{ty}: told though never shown");
        run(&mut p, "kill @e[tag=z]");
    }
    finish(p, dir);
}

/// World with a data pack: `advancement` rewards the function `t:reward`, made of `commands`.
fn rewarding_world(tag: &str, trigger: &str, commands: &str) -> (Probe, std::path::PathBuf) {
    let (mut p, dir) = new_world(tag);
    p.s.sent.insert((0, 0));
    let advancement = json!({
        "criteria": { "c": { "trigger": trigger } },
        "rewards": { "function": "t:reward" },
    });
    for (path, text) in [
        ("pack.mcmeta", r#"{"pack":{"description":"t","min_format":129,"max_format":129}}"#.to_owned()),
        ("data/t/advancement/a.json", advancement.to_string()),
        ("data/t/function/reward.mcfunction", commands.to_owned()),
    ] {
        let file = dir.join("datapacks").join("t").join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("pack folder");
        std::fs::write(file, text).expect("pack file");
    }
    run(&mut p, "reload");
    assert!(p.s.trig_active(trigger), "advancement not loaded");
    (p, dir)
}

/// Shoots, from the player, a tagged arrow at the target block in x = 8; ticks until the reward ran.
fn shoot_the_target(p: &mut Probe) {
    run(p, "setblock 8 -59 0 minecraft:target");
    let Nbt::IntArray(me) = nbtio::uuid_nbt(p.s.uuid) else { panic!("UUID") };
    let me = format!("[I;{},{},{},{}]", me[0], me[1], me[2], me[3]);
    run(
        p,
        &format!(
            "summon arrow 3.5 -58.5 0.5 {{Tags:[\"x\"],NoGravity:1b,Motion:[3.0,0.0,0.0],pickup:1b,Owner:{me},item:{{id:\"minecraft:spectral_arrow\",count:1}}}}"
        ),
    );
    let earned = |p: &Probe| p.s.prog.done(p.s.prog.tree.index["t:a"]);
    for _ in 0..10 {
        ticks(p, 1);
        if earned(p) {
            return;
        }
    }
    panic!("the target was not hit");
}

/// The reward of the very hit of an arrow finds that arrow, where it hit, with its tags and its
/// stack, and what it changes stays: a tag, `/data`; the rest of the impact stays too.
#[test]
fn a_reward_function_finds_and_changes_the_arrow_that_earned_it() {
    let (mut p, dir) = rewarding_world(
        "m06-reward-arrow",
        "minecraft:target_hit",
        "execute positioned 8 -58.5 0.5 run tag @e[type=arrow,tag=x,distance=..0.5,nbt={item:{id:\"minecraft:spectral_arrow\"}}] add hit\n\
         data merge entity @e[type=arrow,tag=hit,limit=1] {CustomName:\"Bob\",damage:7d}\n\
         tag @e[type=arrow,tag=hit] add last\n",
    );
    shoot_the_target(&mut p);
    assert_eq!(count(&mut p, "@e[type=arrow,tag=x,tag=hit,tag=last,name=Bob,nbt={damage:7d}]"), 1, "changes lost");
    assert_eq!(count(&mut p, "@e[type=arrow,nbt={inGround:1b,item:{id:\"minecraft:spectral_arrow\"}}]"), 1, "impact lost");
    let id = p.s.proj.list[0].id;
    p.take_events();
    ticks(&mut p, 1);
    let named = entity_events(p.take_events()).into_iter().any(|e| {
        matches!(e, EntityEvent::Data { id: i, values } if i == id && values.contains(&(2, Meta::Text(Some(Nbt::String("Bob".into()))))))
    });
    assert!(named, "the name did not reach the clients");
    finish(p, dir);
}

/// The stack `/item` puts in the arrow from the reward of its hit stays there too.
#[test]
fn a_reward_function_changes_the_stack_of_the_arrow_that_earned_it() {
    let (mut p, dir) = rewarding_world(
        "m06-reward-item",
        "minecraft:target_hit",
        "data merge entity @e[type=arrow,tag=x,limit=1] {item:{id:\"minecraft:arrow\",count:1}}\n\
         item replace entity @e[type=arrow,tag=x] contents with minecraft:tipped_arrow\n",
    );
    shoot_the_target(&mut p);
    assert_eq!(p.s.proj.list[0].item.id, "minecraft:tipped_arrow", "stack lost");
    finish(p, dir);
}

/// `/data` from the reward of a hit does not bring back the arrow that hit spends.
#[test]
fn a_reward_function_does_not_revive_a_spent_arrow() {
    let (mut p, dir) = rewarding_world(
        "m06-reward-spent",
        "minecraft:player_hurt_entity",
        "execute store result score S3 o run data merge entity @e[type=arrow,tag=x,limit=1] {damage:7d}\n",
    );
    run(&mut p, "scoreboard objectives add o dummy");
    run(&mut p, "summon pig 6.5 -59 0.5 {NoAI:1b,NoGravity:1b}");
    shoot_the_target(&mut p);
    assert_eq!(count(&mut p, "@a[scores={o=1..}]"), 1, "the arrow was not found");
    assert_eq!(count(&mut p, "@e[type=arrow]"), 0, "the spent arrow is still there");
    finish(p, dir);
}

/// The reward sends the arrow elsewhere: it is there, stopped, once its tick is over.
#[test]
fn a_reward_function_moves_the_arrow_that_earned_it() {
    let (mut p, dir) =
        rewarding_world("m06-reward-tp", "minecraft:target_hit", "tp @e[type=arrow,tag=x] 4.5 -40 4.5\n");
    shoot_the_target(&mut p);
    let at = p.s.proj.list[0].pos;
    assert!(crate::mobs::mth::dist2(at, [4.5, -40.0, 4.5]) < 0.02, "arrow at {at:?}");
    finish(p, dir);
}

/// A falling anvil moved by the reward of the hurt it deals lands where it was sent.
#[test]
fn a_reward_function_moves_the_anvil_that_earned_it() {
    let (mut p, dir) = rewarding_world(
        "m06-reward-anvil",
        "minecraft:entity_hurt_player",
        "tp @e[type=falling_block,tag=x] 5.5 -60 5.5\n",
    );
    p.s.game_mode = 0;
    run(&mut p, "effect give S3 minecraft:resistance 100 3 true");
    run(&mut p, "summon falling_block 0.5 -54 0.5 {Tags:[\"x\"],Time:1,BlockState:{Name:\"minecraft:anvil\"},HurtEntities:1b,FallHurtAmount:2f}");
    until_gone(&mut p, "@e[type=falling_block]");
    assert!(p.s.prog.done(p.s.prog.tree.index["t:a"]), "the anvil did not hurt the player");
    let anvils = |p: &mut Probe, at: &str| {
        let src = p.s.server_source();
        p.s.perform(src, &format!("execute if block {at} #minecraft:anvil")).0
    };
    assert!(anvils(&mut p, "5 -60 5"), "not where the command sent it");
    assert!(!anvils(&mut p, "0 -60 0"), "landed as if nothing had moved it");
    finish(p, dir);
}

/// The numbers of a cloud are read whatever their type.
#[test]
fn a_cloud_reads_whole_numbers() {
    let (mut p, dir) = new_world("m06-cloud-numbers");
    run(&mut p, "summon area_effect_cloud 8 -60 8 {Radius:5,RadiusPerTick:1,RadiusOnUse:-2,Duration:100,potion_duration_scale:3}");
    let c = &p.s.proj.clouds[0];
    assert_eq!((c.radius, c.radius_per_tick, c.radius_on_use, c.duration_scale), (5.0, 1.0, -2.0, 3.0));
    finish(p, dir);
}

/// An item killed by command goes with the event of an item: the wool among them is not heard.
#[test]
fn a_killed_item_is_the_source_of_its_event() {
    use crate::mobs::recent::vibration::Src;
    let (mut p, dir) = new_world("m06-item-killed");
    for (item, dampens) in [("white_wool", true), ("stone", false)] {
        run(&mut p, &format!("summon item 8.5 -60 8.5 {{Item:{{id:\"minecraft:{item}\",count:1}}}}"));
        p.s.mobs.rec.vib.log.clear();
        run(&mut p, "kill @e[type=item]");
        let heard: Vec<_> = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:entity_die").map(|e| e.2).collect();
        assert_eq!(heard, [Some(Src::Item { player: None, dampens })], "{item}");
        ticks(&mut p, 1);
    }
    finish(p, dir);
}

/// The families without a compound of their own are found, tagged, named, moved and killed by the
/// commands, and leave the scoreboard. The clients are told the move by the command itself.
#[test]
fn commands_reach_every_family_without_a_compound() {
    let (mut p, dir) = scored_world("m06-families");
    for ty in MADE.into_iter().chain(["lightning_bolt"]) {
        make(&mut p, ty);
        enroll(&mut p, ty);
        run(&mut p, "data merge entity @e[tag=z,limit=1] {CustomName:\"Bob\"}");
        assert_eq!(count(&mut p, &format!("@e[type={ty},tag=z,name=Bob,scores={{o=1}},team=red]")), 1, "{ty}: /data");
        let evs = entity_events(run(&mut p, "tp @e[tag=z] 10.5 -50 8.5"));
        assert_eq!(count(&mut p, "@e[tag=z,x=10.5,y=-50,z=8.5,distance=..0.01]"), 1, "{ty}: /tp");
        assert_eq!(moves(&evs), [[10.5, -50.0, 8.5]], "{ty}: its move for the clients");
        let src = p.s.server_source();
        assert_eq!(p.s.perform(src, "kill @e[tag=z]"), (true, 1), "{ty}: /kill");
        ticks(&mut p, 1);
        assert_eq!(count(&mut p, &format!("@e[type={ty}]")), 0, "{ty}: still there");
        off_the_scoreboard(&p, ty);
    }
    finish(p, dir);
}

/// An entity that ends by itself (spent, landed, exploded, picked by age, let go) leaves the
/// scoreboard and its team like a killed one.
#[test]
fn entities_that_end_by_themselves_leave_the_scoreboard() {
    let (mut p, dir) = scored_world("m06-ends");
    for (ty, own) in [
        ("area_effect_cloud", "Duration:3,WaitTime:0,Radius:1f"),
        ("tnt", "fuse:3"),
        ("falling_block", "Time:1,BlockState:{Name:\"minecraft:sand\"}"),
        ("snowball", "Motion:[0,-1,0]"),
        ("shulker_bullet", "Motion:[0,-1,0]"),
        ("item", "Age:5998s,Item:{id:\"minecraft:stone\",count:1}"),
        ("experience_orb", "Age:5998s,Value:1s"),
        ("lightning_bolt", "Fire:0s"),
    ] {
        run(&mut p, &format!("summon {ty} 8.5 -55 8.5 {{Tags:[\"z\"],{own}}}"));
        enroll(&mut p, ty);
        until_gone(&mut p, "@e[tag=z]");
        off_the_scoreboard(&p, ty);
    }
    for ty in MADE {
        make(&mut p, ty);
        enroll(&mut p, ty);
        if ty == "fishing_bobber" {
            // Its owner puts the rod away.
            let slot = 36 + p.s.held as usize;
            p.s.slots[slot] = None;
        }
        until_gone(&mut p, "@e[tag=z]");
        off_the_scoreboard(&p, ty);
    }
    finish(p, dir);
}

/// A vehicle broken by damage, a crystal struck by the player and the crystals the dragon's return
/// uses up leave the scoreboard.
#[test]
fn broken_vehicles_and_crystals_leave_the_scoreboard() {
    let (mut p, dir) = scored_world("m06-broken");
    p.s.game_mode = 1;
    for ty in ["minecart", "chest_minecart", "oak_boat", "oak_chest_boat"] {
        run(&mut p, &format!("summon {ty} 8.5 -60 8.5 {{Tags:[\"z\"]}}"));
        enroll(&mut p, ty);
        run(&mut p, "damage @e[tag=z,limit=1] 100 minecraft:generic");
        until_gone(&mut p, "@e[tag=z]");
        ticks(&mut p, 1);
        off_the_scoreboard(&p, ty);
    }
    let crystal = |p: &mut Probe| {
        run(p, "summon end_crystal 2.5 -60 0.5 {Tags:[\"z\"]}");
        enroll(p, "crystal");
        p.s.mobs.end.crystals.last().expect("crystal").id
    };
    let id = crystal(&mut p);
    assert!(p.s.crystal_attacked(id), "not a crystal");
    assert!(p.s.mobs.end.crystals.iter().all(|c| c.removed), "the crystal withstood the blow");
    off_the_scoreboard(&p, "struck crystal");
    ticks(&mut p, 1);
    let id = crystal(&mut p);
    p.s.respawn_stage_tick(crate::mobs::end::fight::Stage::SummoningDragon, &[id], 100);
    assert!(p.s.mobs.end.crystals.iter().all(|c| c.removed), "crystal not used up");
    off_the_scoreboard(&p, "crystal of the dragon's return");
    finish(p, dir);
}

/// A tagged TNT or falling block that goes through a Nether portal is the same entity on the other
/// side: tags, UUID, score and team kept, nothing left behind.
#[test]
fn a_portal_keeps_the_tags_the_uuid_and_the_scores() {
    for (ty, own) in [("tnt", "fuse:200"), ("falling_block", "Time:1,BlockState:{Name:\"minecraft:stone\"}")] {
        let (mut p, dir) = scored_world(&format!("m06-portal-{ty}"));
        let base = crate::portal_tests::build_lit_frame(&mut p.s, [8, 0, 8]);
        let (x, y, z) = (base[0], base[1], f64::from(base[2]) + 0.5);
        run(&mut p, &format!("summon {ty} {x} {y} {z} {{Tags:[\"z\"],NoGravity:1b,UUID:[I;1,2,3,4],{own}}}"));
        enroll(&mut p, ty);
        let mut there = None;
        for _ in 0..20 {
            ticks(&mut p, 1);
            let nether = p.s.dims.parked.iter().find(|w| w.dim.name == crate::dims::NETHER);
            there = nether.and_then(|w| w.bs.entities.list.iter().find(|e| !e.removed)).map(|e| (e.uuid, e.kept.clone()));
            if there.is_some() {
                break;
            }
        }
        let (uuid, kept) = there.unwrap_or_else(|| panic!("{ty}: did not go through"));
        assert_eq!(uuid, UUID, "{ty}: UUID");
        assert_eq!(kept.tags, Some(Nbt::List(vec![Nbt::String("z".into())])), "{ty}: tags");
        assert!(p.s.bs.entities.list.iter().all(|e| e.removed), "{ty}: still on this side");
        ticks(&mut p, 1);
        assert_eq!(count(&mut p, "@e[tag=z,scores={o=1},team=red]"), 1, "{ty}: score or team lost on the way");
        finish(p, dir);
    }
}

/// Who threw an item is kept as it is: a guest stays its thrower while the host is the player
/// installed, once the world was closed and opened without that guest, and after `/data`; the same
/// for a UUID nobody has, and for the owner of a primed TNT.
#[test]
fn a_thrower_is_kept_whoever_is_in_the_world() {
    let (mut p, dir) = new_world("m06-thrower");
    let guest = rc_client::offline_uuid("Guest");
    let link = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [8.5, -60.0, 8.5]);
    p.s.as_guest(0, |s| s.drop_from_player(stone(1), true));
    p.s.as_guest(0, |s| s.tnt_prime_by([12, -60, 12], Some(Ent::Player)));
    run(&mut p, "data merge entity @e[type=tnt,limit=1] {fuse:3000s}");
    let thrown = |p: &Probe| p.s.life.drops.iter().map(|d| nbtio::uuid(p.s.item_ent_nbt(d).get("Thrower"))).collect::<Vec<_>>();
    let primed = |p: &Probe| {
        p.s.bs.entities.list.iter().map(|e| nbtio::uuid(p.s.sim_entity_nbt(e).get("owner"))).collect::<Vec<_>>()
    };
    assert_eq!((thrown(&p), primed(&p)), (vec![Some(guest)], vec![Some(guest)]), "the host installed");
    let from_guest = "execute as @e[type=item] on origin if entity @s[name=Guest]";
    assert_eq!(result(&mut p, from_guest), 1, "execute on origin");
    p.s.save(true);
    drop(link);
    drop(p);
    let mut p = open_world(&dir);
    assert_eq!((thrown(&p), primed(&p)), (vec![Some(guest)], vec![Some(guest)]), "opened without the guest");
    run(&mut p, "data merge entity @e[type=item,limit=1] {Age:5s}");
    run(&mut p, "data merge entity @e[type=tnt,limit=1] {fuse:2000s}");
    assert_eq!((thrown(&p), primed(&p)), (vec![Some(guest)], vec![Some(guest)]), "/data");
    run(&mut p, "kill @e[type=item]");
    run(&mut p, "summon item 12.5 -60 4.5 {Item:{id:\"minecraft:dirt\",count:1},Thrower:[I;1,2,3,4]}");
    run(&mut p, "data merge entity @e[type=item,limit=1] {Age:5s}");
    assert_eq!(thrown(&p), [Some(UUID)], "a thrower nobody knows");
    finish(p, dir);
}

/// An item a guest threw and the host picks up: the guest's advancement (its item taken by an
/// entity) and the host's (an item thrown by someone), neither the other way round. A TNT the guest
/// primed kills for the guest.
#[test]
fn a_guest_gets_the_credit_of_what_it_threw_and_primed() {
    let (mut p, dir) = new_world("m06-guest-credit");
    let names = ["thrown_item_picked_up_by_entity", "thrown_item_picked_up_by_player", "player_killed_entity"];
    let raw: BTreeMap<_, _> = names
        .iter()
        .map(|t| (format!("test:{t}"), json!({ "criteria": { "c": { "trigger": format!("minecraft:{t}") } } })))
        .collect();
    p.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    let at = [30.5, -60.0, 0.5];
    p.s.load_now(&[(1, 0), (2, 0)]);
    let _link = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", at);
    let done = |s: &crate::server::Server| -> Vec<&str> {
        names.into_iter().filter(|t| s.prog.done(s.prog.tree.index[&format!("test:{t}")])).collect()
    };
    p.s.as_guest(0, |s| s.drop_from_player(stone(1), true));
    let feet = p.s.pos;
    let item = p.s.life.drops.last_mut().expect("item thrown");
    (item.pos, item.pickup_delay) = (feet, 0);
    p.s.pick_up_touched_drops();
    assert!(p.s.life.drops.iter().all(|d| d.is_removed()), "not picked up");
    assert_eq!(done(&p.s), ["thrown_item_picked_up_by_player"], "host");
    assert_eq!(p.s.as_guest(0, |s| done(s)), ["thrown_item_picked_up_by_entity"], "guest");
    run(&mut p, "summon pig 10.5 -60 12.5 {NoAI:1b,Health:1f}");
    p.s.as_guest(0, |s| s.tnt_prime_by([10, -60, 10], Some(Ent::Player)));
    run(&mut p, "data merge entity @e[type=tnt,limit=1] {fuse:2s}");
    ticks(&mut p, 4);
    assert_eq!(done(&p.s), ["thrown_item_picked_up_by_player"], "host credited with the guest's TNT");
    let guest = p.s.as_guest(0, |s| done(s));
    assert_eq!(guest, ["thrown_item_picked_up_by_entity", "player_killed_entity"], "guest");
    finish(p, dir);
}

/// An experience orb keeps its tags, its name and its UUID once the world was closed.
#[test]
fn experience_orbs_keep_what_every_entity_has() {
    let (mut p, dir) = new_world("m06-orb-kept");
    run(&mut p, "summon experience_orb 8.5 -55 8.5 {Value:3s,Tags:[\"a\"],CustomName:\"Bob\",NoGravity:1b,UUID:[I;1,2,3,4]}");
    p.s.save(true);
    drop(p);
    let mut p = open_world(&dir);
    assert_eq!(count(&mut p, "@e[type=experience_orb,tag=a,name=Bob,nbt={Value:3s,NoGravity:1b,UUID:[I;1,2,3,4]}]"), 1);
    finish(p, dir);
}

/// Damage to an item on the ground is heard (sculk), with the living entity behind it.
#[test]
fn a_damaged_item_is_heard() {
    let (mut p, dir) = new_world("m06-item-heard");
    run(&mut p, "summon item 8.5 -60 8.5 {Item:{id:\"minecraft:stone\",count:1}}");
    let id = p.s.life.drops[0].id;
    p.s.mobs.rec.vib.log.clear();
    assert!(p.s.item_hurt(id, "minecraft:player_attack", 1.0, Some(Ent::Player)));
    let heard: Vec<_> = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:entity_damage").map(|e| e.2).collect();
    assert_eq!(heard, [Some(crate::mobs::recent::vibration::Src::Living(Ent::Player))]);
    finish(p, dir);
}

/// A trial spawner that turns ominous takes away whatever it follows, a mob or not, with its
/// flames.
#[test]
fn an_ominous_trial_spawner_removes_what_it_follows() {
    let (mut p, dir) = new_world("m06-trial");
    p.s.set_difficulty(2, true);
    let config = "{spawn_potentials:[{data:{entity:{id:\"minecraft:armor_stand\"}},weight:1}],total_mobs:2f,simultaneous_mobs:1f,ticks_between_spawn:20}";
    run(&mut p, &format!("setblock 5 -60 0 minecraft:trial_spawner{{normal_config:{config},ominous_config:{config}}}"));
    let stand = "@e[type=armor_stand,tag=!seen]";
    for _ in 0..200 {
        ticks(&mut p, 1);
        if count(&mut p, stand) == 1 {
            break;
        }
    }
    run(&mut p, &format!("tag {stand} add seen"));
    p.s.add_effect(crate::effects::Inst::new("minecraft:bad_omen", 2000, 1));
    let _ = p.take_events();
    until_gone(&mut p, "@e[tag=seen]");
    let flames = p.take_events().iter().filter(|e| matches!(e, Event::LevelEvent { kind: 3012, .. })).count();
    assert!(flames >= 1, "gone without its flames");
    finish(p, dir);
}

/// Whether `target` has the key `invulnerable_time`, and its value.
fn protected_for(p: &mut Probe, target: &str) -> Option<i32> {
    let src = p.s.server_source();
    let (there, _) = p.s.perform(src, &format!("execute if data entity {target} invulnerable_time"));
    there.then(|| result(p, &format!("data get entity {target} invulnerable_time")))
}

/// The temporary invulnerability of any entity runs out: one tick less at the start of each of its
/// ticks, none while the game is frozen, and the key is gone at the end.
#[test]
fn temporary_invulnerability_runs_out_for_every_family() {
    let (mut p, dir) = new_world("m06-invulnerable-time");
    let cast = |p: &mut Probe| {
        let slot = 36 + p.s.held as usize;
        p.s.slots[slot] = Some(Stack { id: "minecraft:fishing_rod".into(), count: 1, components: None });
        assert!(p.s.fishing_rod_use(0), "bobber not cast");
        run(p, "data merge entity @e[type=fishing_bobber,limit=1] {invulnerable_time:3}");
    };
    for (ty, own) in [
        ("tnt", "fuse:200s,"),
        ("falling_block", "BlockState:{Name:\"minecraft:stone\"},"),
        ("item", "Item:{id:\"minecraft:stone\",count:1},"),
        ("experience_orb", "Value:3s,"),
        ("arrow", ""),
        ("snowball", ""),
        ("fireball", ""),
        ("shulker_bullet", ""),
        ("firework_rocket", "LifeTime:200,"),
        ("eye_of_ender", ""),
        ("llama_spit", ""),
        ("area_effect_cloud", "Duration:200,Radius:3f,"),
        ("end_crystal", ""),
        ("fishing_bobber", ""),
    ] {
        let one = format!("@e[type={ty},limit=1]");
        if ty == "fishing_bobber" {
            cast(&mut p);
        } else {
            run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{{own}NoGravity:1b,invulnerable_time:3}}"));
        }
        assert_eq!(protected_for(&mut p, &one), Some(3), "{ty}: read");
        p.s.cmd.ticking.set_frozen(true);
        ticks(&mut p, 2);
        assert_eq!(protected_for(&mut p, &one), Some(3), "{ty}: frozen");
        p.s.cmd.ticking.set_frozen(false);
        ticks(&mut p, 1);
        assert_eq!(protected_for(&mut p, &one), Some(2), "{ty}: after one tick");
        ticks(&mut p, 2);
        assert_eq!(count(&mut p, &one), 1, "{ty}: gone too early for this test");
        assert_eq!(protected_for(&mut p, &one), None, "{ty}: after three ticks");
        run(&mut p, &format!("kill @e[type={ty}]"));
        ticks(&mut p, 1);
    }
    finish(p, dir);
}

/// An End crystal takes no hit while its temporary invulnerability lasts.
#[test]
fn a_crystal_is_protected_for_a_while() {
    let (mut p, dir) = new_world("m06-crystal-protected");
    run(&mut p, "summon end_crystal 8.5 -50 8.5 {invulnerable_time:2}");
    let id = p.s.mobs.end.crystals[0].id;
    assert!(!p.s.crystal_hurt(id, "minecraft:in_wall", None), "hit while protected");
    ticks(&mut p, 2);
    assert!(p.s.crystal_hurt(id, "minecraft:in_wall", None), "still protected");
    finish(p, dir);
}

/// A protected End crystal, for a while or for good, gives way to whatever a creative player
/// causes: an arrow, a trident, the blast of a primed TNT, a guest's too, whatever the mode of the
/// host. The same in survival, or from nobody, leaves it there.
#[test]
fn a_creative_player_breaks_a_protected_crystal_from_afar() {
    let (mut p, dir) = new_world("m06-crystal-creative");
    let _link = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [0.5, -60.0, -10.5]);
    let owner = |uuid: u128| {
        let Nbt::IntArray(u) = nbtio::uuid_nbt(uuid) else { panic!("UUID") };
        format!("[I;{},{},{},{}]", u[0], u[1], u[2], u[3])
    };
    let (host, guest) = (owner(p.s.uuid), owner(rc_client::offline_uuid("Guest")));
    let shot = "NoGravity:1b,Motion:[2.0,0.0,0.0]";
    for protection in ["invulnerable_time:200", "Invulnerable:1b"] {
        for (what, attack) in [
            ("arrow", format!("summon arrow 6.5 -49.0 8.5 {{{shot},Owner:OWNER}}")),
            ("trident", format!("summon trident 6.5 -49.0 8.5 {{{shot},Owner:OWNER}}")),
            ("TNT", "summon tnt 6.5 -50 8.5 {NoGravity:1b,fuse:1s,owner:OWNER}".to_owned()),
        ] {
            // Mode of the host, mode of the guest, author, whether the crystal gives way.
            for (host_mode, guest_mode, by, breaks) in [
                (0, 1, &host, false),
                (1, 0, &host, true),
                (1, 0, &guest, false),
                (0, 1, &guest, true),
                (1, 1, &owner(UUID), false),
            ] {
                p.s.game_mode = host_mode;
                p.s.as_guest(0, |s| s.game_mode = guest_mode);
                run(&mut p, &format!("summon end_crystal 8.5 -50 8.5 {{{protection}}}"));
                let health = p.s.life.vit.health;
                run(&mut p, &attack.replace("OWNER", by));
                ticks(&mut p, 3);
                assert_eq!(health, p.s.life.vit.health, "{what}: the player is out of reach of this test");
                let left = count(&mut p, "@e[type=end_crystal]");
                assert_eq!(
                    left,
                    i32::from(!breaks),
                    "{what}, {protection}, host in mode {host_mode}, guest in mode {guest_mode}, by {by}"
                );
                for ty in ["end_crystal", "arrow", "trident", "tnt", "item"] {
                    let src = p.s.server_source();
                    p.s.perform(src, &format!("kill @e[type={ty}]"));
                }
                ticks(&mut p, 1);
            }
        }
    }
    finish(p, dir);
}

/// A protected projectile or falling block that is hurt does not send its velocity again.
#[test]
fn a_protected_projectile_is_not_marked_hurt() {
    let (mut p, dir) = new_world("m06-protected-velocity");
    for (own, again) in [("", true), ("invulnerable_time:200,", false), ("Invulnerable:1b,", false)] {
        run(&mut p, &format!("summon arrow 8.5 -50 8.5 {{{own}NoGravity:1b}}"));
        run(&mut p, &format!("summon falling_block 8.5 -50 8.5 {{{own}NoGravity:1b,BlockState:\"minecraft:stone\"}}"));
        let mut arrow = p.s.proj.list.pop().expect("arrow");
        arrow.sync_velocity = false;
        p.s.proj_hurt(&mut arrow);
        assert_eq!(arrow.sync_velocity, again, "arrow {own}");
        let id = p.s.bs.entities.list[0].id;
        p.s.bs.entities.list[0].track.sync_velocity = false;
        p.s.hurt_other(Target::Sim(id), "minecraft:arrow", None, 2.0, ((0.0, 1.0), false));
        assert_eq!(p.s.bs.entities.list[0].track.sync_velocity, again, "falling block {own}");
        p.s.bs.entities.list.clear();
    }
    finish(p, dir);
}

/// `/data` on a burning bobber leaves its fire on screen.
#[test]
fn a_burning_bobber_changed_by_data_still_burns() {
    let (mut p, dir) = new_world("m06-burning-bobber");
    p.s.sent.insert((0, 0));
    make(&mut p, "fishing_bobber");
    let id = p.s.proj.hooks.iter().flatten().next().expect("bobber").p.id;
    ticks(&mut p, 1);
    p.s.proj.hooks.iter_mut().flatten().for_each(|h| h.p.fire = 200);
    let one = "@e[type=fishing_bobber,limit=1]";
    // On fire (bit 0) and glowing (bit 6).
    assert_eq!(data_sent(&mut p, id, &format!("data merge entity {one} {{Glowing:1b}}")), [(0, Meta::Byte(0x41))]);
    finish(p, dir);
}

/// A falling block of air is gone at its first tick, without a block nor an item.
#[test]
fn a_falling_block_of_air_vanishes() {
    let (mut p, dir) = new_world("m06-falling-air");
    run(&mut p, "summon falling_block 8.5 -60 8.5 {BlockState:{Name:\"minecraft:air\"}}");
    assert_eq!(count(&mut p, "@e[type=falling_block]"), 1, "not summoned");
    ticks(&mut p, 1);
    assert_eq!(count(&mut p, "@e[type=falling_block]"), 0, "still there");
    ticks(&mut p, 2);
    assert_eq!(count(&mut p, "@e[type=item]"), 0, "an item");
    result(&mut p, "execute if block 8 -60 8 minecraft:air");
    finish(p, dir);
}

/// A falling wall torch, banner, sign or head has the name of the standing one; a coral fan keeps
/// that of its wall form.
#[test]
fn a_falling_wall_block_has_the_name_of_the_standing_one() {
    let (mut p, dir) = new_world("m06-wall-names");
    for (block, name) in [
        ("white_wall_banner", "white_banner"),
        ("wall_torch", "torch"),
        ("oak_wall_hanging_sign", "oak_hanging_sign"),
        ("creeper_wall_head", "creeper_head"),
        ("tube_coral_wall_fan", "tube_coral_wall_fan"),
        ("cobblestone_wall", "cobblestone_wall"),
    ] {
        run(&mut p, &format!("summon falling_block 8.5 -50 8.5 {{NoGravity:1b,BlockState:\"minecraft:{block}\"}}"));
        let id = p.s.bs.entities.list[0].id;
        let named = rc_text::Component::translate(format!("block.minecraft.{name}"), Vec::new());
        let falling =
            rc_text::Component::translate("entity.minecraft.falling_block_type", vec![rc_text::Arg::Component(named)]);
        assert_eq!(p.s.ent_name(E::Other(id)), falling, "{block}");
        p.s.bs.entities.list.clear();
    }
    finish(p, dir);
}

/// Without a name of its own, a falling block is named after its block and a villager after its
/// trade.
#[test]
fn falling_blocks_and_villagers_have_the_name_of_what_they_are() {
    let (mut p, dir) = new_world("m06-type-names");
    run(&mut p, "summon falling_block 8.5 -50 8.5 {BlockState:{Name:\"minecraft:anvil\"},NoGravity:1b}");
    run(&mut p, "summon villager 4.5 -60 4.5 {NoAI:1b,VillagerData:{profession:\"minecraft:farmer\",level:2,type:\"minecraft:plains\"}}");
    let id = p.s.bs.entities.list[0].id;
    let falling = rc_text::Component::translate(
        "entity.minecraft.falling_block_type",
        vec![rc_text::Arg::Component(rc_text::Component::translate("block.minecraft.anvil", Vec::new()))],
    );
    assert_eq!(p.s.ent_name(E::Other(id)), falling);
    let farmer = p.s.mobs.list.iter().find(|m| m.kind == Kind::Villager).expect("villager").id;
    let trade = rc_text::Component::translate("entity.minecraft.villager.farmer", Vec::new());
    assert_eq!(p.s.ent_name(E::Mob(farmer)), trade);
    let plain = crate::commands::cmds_ents::plain;
    for (ty, name) in [("falling_block", plain(&falling)), ("villager", plain(&trade))] {
        assert_eq!(count(&mut p, &format!("@e[type={ty},name=\"{name}\"]")), 1, "{ty}: not found as {name}");
    }
    run(&mut p, "data merge entity @e[type=falling_block,limit=1] {CustomName:\"x\"}");
    assert_eq!(count(&mut p, "@e[type=falling_block,name=x]"), 1);
    finish(p, dir);
}

/// A falling block gives the block it becomes the data it carried, over those of a new one.
#[test]
fn a_falling_block_gives_its_data_to_its_block() {
    let (mut p, dir) = new_world("m06-block-data");
    let data = "TileEntityData:{Items:[{Slot:4b,id:\"minecraft:stone\",count:3}],CustomName:\"Loot\"}";
    run(&mut p, &format!("summon falling_block 8.5 -57 8.5 {{BlockState:{{Name:\"minecraft:chest\"}},{data}}}"));
    assert_eq!(count(&mut p, &format!("@e[type=falling_block,nbt={{{data}}}]")), 1, "not kept");
    p.s.save(true);
    drop(p);
    let mut p = open_world(&dir);
    assert_eq!(count(&mut p, &format!("@e[type=falling_block,nbt={{{data}}}]")), 1, "not saved");
    ticks(&mut p, 40);
    assert_eq!(count(&mut p, "@e[type=falling_block]"), 0, "not landed");
    result(&mut p, "execute if block 8 -60 8 minecraft:chest{Items:[{Slot:4b,id:\"minecraft:stone\",count:3}],CustomName:\"Loot\"}");
    result(&mut p, "execute if items block 8 -60 8 container.4 minecraft:stone");
    finish(p, dir);
}

/// A projectile read back by `/data` starts its next move from where it was put.
#[test]
fn a_projectile_moved_by_data_has_no_old_place() {
    let (mut p, dir) = new_world("m06-projectile-old-place");
    run(&mut p, "summon arrow 8.5 -50 8.5 {NoGravity:1b,Motion:[0.0,0.0,0.5]}");
    ticks(&mut p, 1);
    run(&mut p, "data merge entity @e[type=arrow,limit=1] {Pos:[4.5,-52.0,4.5]}");
    let a = &p.s.proj.list[0];
    assert_eq!((a.pos, a.old_pos), ([4.5, -52.0, 4.5], [4.5, -52.0, 4.5]));
    finish(p, dir);
}

/// No more than 1024 tags on an entity, whatever its family.
#[test]
fn an_entity_takes_1024_tags() {
    let (mut p, dir) = new_world("m06-tag-limit");
    let tags: Vec<String> = (0..1023).map(|i| format!("\"t{i}\"")).collect();
    for (ty, own) in [("tnt", "fuse:200s,"), ("item", "Item:{id:\"minecraft:stone\",count:1},"), ("pig", "NoAI:1b,")] {
        run(&mut p, &format!("summon {ty} 8.5 -50 8.5 {{{own}NoGravity:1b,Tags:[{}]}}", tags.join(",")));
        let mut add = |tag: &str| {
            let src = p.s.server_source();
            p.s.perform(src, &format!("tag @e[type={ty},limit=1] add {tag}")).0
        };
        assert!(!add("t7"), "{ty}: already there");
        assert!(add("last"), "{ty}: the 1024th");
        assert!(!add("more"), "{ty}: the 1025th");
    }
    finish(p, dir);
}
