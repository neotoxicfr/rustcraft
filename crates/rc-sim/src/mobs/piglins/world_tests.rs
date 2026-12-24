//! Family F13 end to end on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`, flat Overworld
//! map): hostile piglin without gold, bartering of an ingot, zombification, hoglin that
//! charges and launches, warped fungus that soothes it, zombified piglin neutral then angry
//! with its fellows, save; demo world for screenshots. The exact tick of the zombification is
//! checked tick by tick on a fresh flat world, without the test world.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::super::species::Kind;
use super::super::tests::{chunks_around, drain_until, kind_id, prep, run_ticks, saved};
use crate::tests::{start_test, test_world};

fn pig_prep(world: &std::path::Path, tag: &str, mode: i32, items: &[(&str, i32)]) -> std::path::PathBuf {
    let dir = prep(world, tag, mode, "normal", items);
    let lp = dir.join("level.dat");
    let mut root = crate::nbtio::read_dat(&lp).unwrap();
    if let Some(d) = crate::nbtio::get_mut(&mut root, "Data") {
        crate::nbtio::set(d, "allowCommands", Nbt::Byte(1));
    }
    std::fs::write(&lp, crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).unwrap();
    dir
}

/// Chunks loaded and player ready before the first command (50 ticks of play, in ticks rather than
/// a sleep: under load, a sleep covers fewer of them).
fn settle(s: &rc_client::Session, pos: [f64; 3]) {
    super::super::tests::settle(s, pos, 50);
}

/// Commands are handled in order with the other packets: no pause needed after one.
fn cmd(s: &rc_client::Session, c: &str) {
    s.link.send_command(c).unwrap();
}

fn added(s: &rc_client::Session, data: &rc_data::VersionData, kind: &str) -> i32 {
    let k = kind_id(data, kind);
    let mut id = None;
    drain_until(s, 10, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e
            && a.kind == k
        {
            id = Some(a.id);
            return true;
        }
        false
    });
    id.unwrap_or_else(|| panic!("{kind} did not appear"))
}

fn item_id(data: &rc_data::VersionData, name: &str) -> i32 {
    data.registry("minecraft:item").unwrap().entries.iter().position(|e| e == name).unwrap() as i32
}

/// The player lost health. The event alone does not say so: it also leaves when only the food
/// level changes.
fn hurt(e: &Event) -> bool {
    matches!(e, Event::Health { health, .. } if *health < 20.0)
}

#[test]
fn a_food_change_is_not_a_hit() {
    let health = |health, food| Event::Health { health, food, saturation: 0.0 };
    assert!(!hurt(&health(20.0, 19)), "a lost food point passes for a hit");
    assert!(hurt(&health(17.0, 20)), "a lost health point is not seen");
}

/// Is the player hit within `secs` seconds of game time? Every tick of them is watched: if the
/// server goes before the end, `run_ticks` panics, where `drain_until` would only stop and leave
/// the player unharmed.
fn hit_within(s: &rc_client::Session, secs: i64) -> bool {
    let mut hit = false;
    run_ticks(s, secs * 20, |e| hit |= hurt(e));
    hit
}

#[test]
fn a_scene_cut_short_is_not_a_quiet_one() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (s, server) = rc_client::memory::session(std::sync::Arc::new(data), 0).unwrap();
    drop(server);
    let watched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hit_within(&s, 8)));
    assert!(watched.is_err(), "server gone, yet the player passes for left alone: hit {watched:?}");
}

/// Survival, without gold: an armed piglin 4 blocks away becomes aggressive (flag 4 of index 15)
/// and hits the player.
#[test]
fn piglin_attacks_player_without_gold() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13atk", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(
        &s,
        &format!(
            "summon minecraft:piglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b,equipment:{{mainhand:{{id:\"minecraft:golden_sword\",count:1}}}}}}",
            p.pos[0] + 4.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let id = added(&s, &data, "minecraft:piglin");
    let (mut aggressive, mut hit) = (false, false);
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id: i, values }) if *i == id => {
                aggressive |= values.iter().any(|(k, v)| *k == 15 && matches!(v, Meta::Byte(b) if b & 4 != 0));
            }
            Event::Health { .. } => hit |= hurt(e),
            _ => {}
        }
        aggressive && hit
    });
    eprintln!("piglin: aggressive {aggressive}, player hit {hit}");
    assert!(aggressive, "the piglin does not attack a player without gold");
    assert!(hit, "the player is not hit");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival, without gold: a piglin with a gold spear does not melee; it lowers the spear
/// (used-item flag, index 8) and charges, then hits the player.
#[test]
fn piglin_with_spear_charges_instead_of_melee() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13spear", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(
        &s,
        &format!(
            "summon minecraft:piglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b,equipment:{{mainhand:{{id:\"minecraft:golden_spear\",count:1}}}}}}",
            p.pos[0] + 6.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let id = added(&s, &data, "minecraft:piglin");
    let (mut using, mut hit, mut stabbed) = (false, false, false);
    drain_until(&s, 40, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id: i, values }) if *i == id => {
                using |= values.iter().any(|(k, v)| *k == 8 && matches!(v, Meta::Byte(b) if b & 1 != 0));
            }
            Event::Health { .. } => hit |= hurt(e),
            // Contact of the lowered spear, sent right after its damage; a melee hit never sends it.
            Event::Entity(EntityEvent::Event { id: i, event: 2 }) if *i == id => stabbed |= hit,
            _ => {}
        }
        using && stabbed
    });
    eprintln!("piglin with spear: spear lowered {using}, player hit {hit}, by the charge {stabbed}");
    assert!(using, "the spear is never lowered");
    assert!(stabbed, "the charge never hurts the player");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival, gold helmet: the piglin does not attack; a given ingot is admired (off-hand)
/// then bartered (items thrown, off-hand emptied).
#[test]
fn piglin_admires_and_barters_gold() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13barter", 0, &[("gold_ingot", 3)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, "item replace entity @s armor.head with minecraft:golden_helmet");
    // Speed 0: it stays where it is summoned, what it throws leaves from a known place. 1.2 blocks
    // away, the player is within its melee reach (1.43 between centres): it could hit.
    let at = [p.pos[0] + 1.2, p.pos[1], p.pos[2]];
    cmd(
        &s,
        &format!(
            "summon minecraft:piglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b,attributes:[{{id:\"minecraft:movement_speed\",base:0.0d}}]}}",
            at[0], at[1], at[2]
        ),
    );
    let id = added(&s, &data, "minecraft:piglin");
    // Watched from its first data on: neither a target taken (aggressive flag) nor a hit.
    let (mut angry, mut hit) = (false, false);
    run_ticks(&s, 30, |e| {
        angry |= matches!(e, Event::Entity(EntityEvent::Data { id: i, values }) if *i == id && aggressive(values));
        hit |= hurt(e);
    });
    s.link.send_interact(id, 0, [0.0, 1.0, 0.0], false).unwrap();
    let gold = item_id(&data, "minecraft:gold_ingot");
    let item = kind_id(&data, "minecraft:item");
    // The piglin throws from just under its eyes; no other item appears there.
    let hand = [at[0], at[1] + f64::from(super::info(Kind::Piglin).eye) - 0.3, at[2]];
    let from_hand = |pos: [f64; 3]| pos.iter().zip(hand).all(|(a, b)| (a - b).abs() < 0.01);
    let (mut admiring, mut emptied, mut thrown, mut bartered) = (false, false, Vec::new(), 0);
    drain_until(&s, 15, |e| {
        match e {
            Event::Entity(EntityEvent::Equipment { id: i, slots }) if *i == id => {
                for (slot, st) in slots {
                    if *slot == 1 {
                        match st {
                            Some(st) if st.item == gold => admiring = true,
                            None if admiring => emptied = true,
                            _ => {}
                        }
                    }
                }
            }
            Event::Entity(EntityEvent::Data { id: i, values }) if *i == id => angry |= aggressive(values),
            Event::Entity(EntityEvent::Add(a)) if a.kind == item && emptied && from_hand(a.pos) => thrown.push(a.id),
            // Its stack: something else than the ingot received.
            Event::Entity(EntityEvent::Data { id: i, values }) if thrown.contains(i) => {
                let other = |v: &(u8, Meta)| matches!(v, (8, Meta::Item(Some(st))) if st.item != gold);
                bartered += values.iter().filter(|v| other(v)).count();
            }
            Event::Health { .. } => hit |= hurt(e),
            _ => {}
        }
        admiring && emptied && bartered > 0
    });
    eprintln!(
        "bartering: admired {admiring}, hand emptied {emptied}, thrown {thrown:?}, {bartered} in exchange, angry {angry}, hit {hit}"
    );
    assert!(admiring, "the ingot is not taken in the off-hand");
    assert!(emptied, "the ingot stays in the off-hand");
    assert!(bartered > 0, "nothing thrown in exchange for the ingot");
    assert!(!angry && !hit, "the piglin attacks a gold-helmeted player: angry {angry}, hit {hit}");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival, gold helmet: an ingot summoned on the ground (`/summon minecraft:item`) 3 blocks from the
/// piglin is a real item entity: seen, reached and picked up, taken in the off-hand.
#[test]
fn piglin_picks_up_summoned_gold() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let (held, left) = ground_case(&world, data, "f13summoned", false);
    assert!(held, "piglin does not pick up the summoned ingot");
    assert_eq!(left, 2, "ingots left in the player's hand");
}

/// Same with one ingot of the player's two dropped (Q key): the other stays in the hand.
#[test]
fn piglin_picks_up_thrown_gold() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let (held, left) = ground_case(&world, data, "f13thrown", true);
    assert!(held, "the piglin does not pick up the dropped ingot");
    assert_eq!(left, 1, "ingots left in the player's hand");
}

/// Piglin 7 blocks toward +x; ingot dropped by the player (looking toward +x) or summoned 4 blocks away.
/// Whether the piglin holds the ingot in the off-hand within 20 s, and the ingots left in the
/// player's hand, out of 2 (saved with the world).
fn ground_case(world: &std::path::Path, data: rc_data::VersionData, tag: &str, thrown: bool) -> (bool, i32) {
    let dir = pig_prep(world, tag, 0, &[("gold_ingot", 2)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, "item replace entity @s armor.head with minecraft:golden_helmet");
    let [x, y, z] = p.pos;
    cmd(
        &s,
        &format!("summon minecraft:piglin {} {y} {z} {{PersistenceRequired:1b,IsImmuneToZombification:1b}}", x + 7.0),
    );
    let id = added(&s, &data, "minecraft:piglin");
    if thrown {
        cmd(&s, "tp @s ~ ~ ~ -90 0");
        // Drop one item, not the whole stack (4).
        s.link.send_player_action(5, [0, 0, 0], 0, 0).unwrap();
    } else {
        cmd(&s, &format!("summon minecraft:item {} {y} {z} {{Item:{{id:\"minecraft:gold_ingot\"}}}}", x + 4.0));
    }
    let gold = item_id(&data, "minecraft:gold_ingot");
    let mut held = false;
    drain_until(&s, 20, |e| {
        if let Event::Entity(EntityEvent::Equipment { id: i, slots }) = e
            && *i == id
        {
            held |= slots.iter().any(|(slot, st)| *slot == 1 && st.as_ref().is_some_and(|st| st.item == gold));
        }
        held
    });
    s.link.disconnect();
    handle.wait();
    let owner = crate::level::Level::read(&dir).unwrap().singleplayer_uuid;
    let player = crate::player::PlayerData::read(&dir, owner.expect("player of the world")).expect("player read");
    let left = player.slots[36].as_ref().filter(|st| st.id == "minecraft:gold_ingot").map_or(0, |st| st.count);
    eprintln!("ground pickup: ingot in off-hand {held}, {left} left to the player");
    let _ = std::fs::remove_dir_all(&dir);
    (held, left)
}

/// Overworld, on a fresh flat world, tick by tick: a piglin and a hoglin keep their species during
/// their first 300 ticks, both change on the next one.
#[test]
fn zombification_waits_for_the_301st_tick() {
    let (mut p, dir) = crate::tests_g3f13::open("zombify");
    p.s.game_mode = 1;
    // 33 blocks apart: they do not fight each other.
    for (kind, x) in [("piglin", 16.5), ("hoglin", -16.5)] {
        let src = p.s.server_source();
        assert!(p.s.perform(src, &format!("summon minecraft:{kind} {x} -60 0.5")).0, "{kind} not summoned");
    }
    for tick in 1..=301 {
        p.s.game_tick();
        p.s.tick += 1;
        let mut kinds: Vec<Kind> = p.s.mobs.list.iter().filter(|m| !m.removed).map(|m| m.kind).collect();
        kinds.sort_by_key(|k| *k as usize);
        let want = if tick <= 300 { [Kind::Piglin, Kind::Hoglin] } else { [Kind::ZombifiedPiglin, Kind::Zoglin] };
        assert_eq!(kinds, want, "tick {tick}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// Overworld: a piglin and a hoglin turn into a zombified piglin and a zoglin, seen by the client.
#[test]
fn piglin_and_hoglin_zombify_in_overworld() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13zomb", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    // Without NBT: finalization (first hunt in 30 s at least).
    cmd(&s, &format!("summon minecraft:piglin {} {} {}", p.pos[0] + 5.0, p.pos[1], p.pos[2]));
    cmd(&s, &format!("summon minecraft:hoglin {} {} {}", p.pos[0] - 5.0, p.pos[1], p.pos[2]));
    let (zp, zo) = (kind_id(&data, "minecraft:zombified_piglin"), kind_id(&data, "minecraft:zoglin"));
    let (mut got_zp, mut got_zo) = (false, false);
    drain_until(&s, 30, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e {
            got_zp |= a.kind == zp;
            got_zo |= a.kind == zo;
        }
        got_zp && got_zo
    });
    eprintln!("zombification: zombified piglin {got_zp}, zoglin {got_zo}");
    assert!(got_zp && got_zo, "no zombification in the Overworld");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Overworld, hard: a Nether portal spawns a zombified piglin on the frame
/// (random ticks accelerated for the test).
#[test]
fn nether_portal_spawns_zombified_piglin() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13portal", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, "difficulty hard");
    let (x, y, z) = (p.pos[0].floor() as i32 + 6, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:obsidian", x, y - 1, z, x + 3, y + 3, z));
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:nether_portal[axis=x]", x + 1, y, z, x + 2, y + 2, z));
    cmd(&s, "gamerule spawn_mobs true");
    cmd(&s, "gamerule spawn_monsters true");
    cmd(&s, "gamerule random_tick_speed 4096");
    let zp = kind_id(&data, "minecraft:zombified_piglin");
    let mut at = None;
    drain_until(&s, 60, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e
            && a.kind == zp
        {
            at = Some(a.pos);
            return true;
        }
        false
    });
    eprintln!("portal: zombified piglin born at {at:?} (frame at y {y})");
    let at = at.expect("no zombified piglin born from the portal");
    // Center of one of the two inner columns: 1.0 from the first is the side of the frame too.
    let column = at[0] - f64::from(x);
    assert!([1.5, 2.5].iter().any(|c| (column - c).abs() < 1e-6), "outside the portal in x");
    assert!((at[1] - f64::from(y)).abs() < 1e-6, "not placed on the frame");
    assert!((at[2] - f64::from(z) - 0.5).abs() < 1e-6, "outside the portal in z");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: a hoglin charges, hits and launches the player. The knockback and the launch leave in
/// one velocity, at the tracking that follows the hit.
#[test]
fn hoglin_attacks_and_throws() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13hog", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    // The knockback lifts only a player whose client says it stands on the ground.
    s.link.send_move(rc_client::link::Move::Pos { pos: p.pos }, true, false).unwrap();
    cmd(
        &s,
        &format!(
            "summon minecraft:hoglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b}}",
            p.pos[0] + 4.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let id = added(&s, &data, "minecraft:hoglin");
    let (mut ev4, mut hit, mut launched) = (false, false, false);
    // The player's id, known by its first hit. The knockback alone lifts a player standing still by
    // 0.2752 (`mob_hit_velocity_is_sent_after_one_simulated_tick`), the launch adds up to 0.49.
    let mut player = None;
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Event { id: i, event: 4 }) if *i == id => ev4 = true,
            Event::Entity(EntityEvent::Damage(rc_proto_v777::entity::DamageEvent { id: i, .. })) if *i != id => player = Some(*i),
            Event::Health { .. } => hit |= hurt(e),
            Event::Entity(EntityEvent::Motion { id: i, velocity }) if player == Some(*i) => {
                launched |= velocity[1] > 0.28;
            }
            _ => {}
        }
        ev4 && hit && launched
    });
    eprintln!("hoglin: hit {ev4}, touched {hit}, launched {launched}");
    assert!(ev4 && hit, "the hoglin does not attack");
    assert!(launched, "the hoglin knocks the player back without launching it");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: a nearby warped fungus soothes the hoglin (no hit in 8 s).
#[test]
fn hoglin_pacified_by_warped_fungus() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13fungus", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("setblock {} {} {} minecraft:warped_fungus", x + 2, y, z + 2));
    cmd(
        &s,
        &format!(
            "summon minecraft:hoglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b}}",
            p.pos[0] + 4.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let _id = added(&s, &data, "minecraft:hoglin");
    let hit = hit_within(&s, 8);
    eprintln!("soothed hoglin: touched {hit}");
    assert!(!hit, "the hoglin attacks near a warped fungus");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: two zombified piglins stay neutral; hit, one gets angry, the other
/// follows (call), the player is hit; save: end of anger and target recorded.
#[test]
fn zombified_piglins_neutral_then_angry() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13zp", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(
        &s,
        &format!(
            "summon minecraft:zombified_piglin {} {} {} {{PersistenceRequired:1b,Tags:[\"rc_hit\"]}}",
            p.pos[0] + 2.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let a = added(&s, &data, "minecraft:zombified_piglin");
    cmd(
        &s,
        &format!(
            "summon minecraft:zombified_piglin {} {} {} {{PersistenceRequired:1b}}",
            p.pos[0] + 6.0,
            p.pos[1],
            p.pos[2] + 3.0
        ),
    );
    let b = added(&s, &data, "minecraft:zombified_piglin");
    let mut hit = hit_within(&s, 5);
    assert!(!hit, "aggressive zombified piglin without provocation");
    // It may have wandered out of range: brought back to 2 blocks before the hit. Designated by its tag:
    // "the closest" sometimes took the other one, which had come closer while wandering, and the hit dealt to the
    // first, left far away, reached nothing.
    cmd(
        &s,
        &format!(
            "tp @e[type=minecraft:zombified_piglin,tag=rc_hit,limit=1] {} {} {}",
            p.pos[0] + 2.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    s.link.send_attack(a).unwrap();
    let (mut angry_a, mut angry_b) = (false, false);
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id, values }) => {
                let ag = values.iter().any(|(k, v)| *k == 15 && matches!(v, Meta::Byte(f) if f & 4 != 0));
                angry_a |= *id == a && ag;
                angry_b |= *id == b && ag;
            }
            Event::Health { .. } => hit |= hurt(e),
            _ => {}
        }
        angry_a && angry_b && hit
    });
    eprintln!("zombified piglins: anger {angry_a}/{angry_b}, player hit {hit}");
    assert!(angry_a && angry_b, "anger does not spread");
    assert!(hit, "the angry zombified piglins never hit the player");
    s.link.disconnect();
    handle.wait();
    // Each mob is saved in the chunk it stands in, not in the player's.
    let ents: Vec<Nbt> = chunks_around(p.pos, 2).into_iter().flat_map(|(cx, cz)| saved(&dir, cx, cz)).collect();
    let hit_one = ents.iter().find(|e| {
        e.get("id").and_then(Nbt::as_str) == Some("minecraft:zombified_piglin")
            && crate::nbtio::list(e.get("Tags")).iter().any(|t| t.as_str() == Some("rc_hit"))
    });
    let hit_one = hit_one.expect("the zombified piglin hit by the player is not saved");
    assert!(
        hit_one.get("angry_at").is_some() && hit_one.get("anger_end_time").and_then(Nbt::as_i64).unwrap_or(-1) > 0,
        "anger not saved: {hit_one:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn aggressive(values: &[(u8, Meta)]) -> bool {
    values.iter().any(|(k, v)| *k == 15 && matches!(v, Meta::Byte(b) if b & 4 != 0))
}

/// Survival, gold helmet: the brute ignores gold and hits anyway.
#[test]
fn brute_ignores_gold_and_attacks() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13brute", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, "item replace entity @s armor.head with minecraft:golden_helmet");
    cmd(
        &s,
        &format!(
            "summon minecraft:piglin_brute {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b,equipment:{{mainhand:{{id:\"minecraft:golden_axe\",count:1}}}}}}",
            p.pos[0] + 3.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let _id = added(&s, &data, "minecraft:piglin_brute");
    let mut hit = false;
    drain_until(&s, 20, |e| {
        hit |= hurt(e);
        hit
    });
    eprintln!("brute: gold-helmeted player hit {hit}");
    assert!(hit, "the brute spares a gold-helmeted player");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Creative: the zoglin attacks a neighboring cow (everything except creepers and zoglins).
#[test]
fn zoglin_attacks_other_mobs() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13zoglin", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(
        &s,
        &format!(
            "summon minecraft:cow {} {} {} {{PersistenceRequired:1b,NoAI:1b}}",
            p.pos[0] + 6.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let cow = added(&s, &data, "minecraft:cow");
    cmd(
        &s,
        &format!("summon minecraft:zoglin {} {} {} {{PersistenceRequired:1b}}", p.pos[0] + 9.0, p.pos[1], p.pos[2]),
    );
    let id = added(&s, &data, "minecraft:zoglin");
    let (mut swing, mut cow_hurt) = (false, false);
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Event { id: i, event: 4 }) if *i == id => swing = true,
            Event::Entity(EntityEvent::Data { id: i, values }) if *i == cow => {
                // Health (index 9) dropping.
                cow_hurt |= values.iter().any(|(k, v)| *k == 9 && matches!(v, Meta::Float(h) if *h < 10.0));
            }
            _ => {}
        }
        swing && cow_hurt
    });
    eprintln!("zoglin: hit {swing}, cow hurt {cow_hurt}");
    assert!(swing && cow_hurt, "the zoglin does not attack the cow");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival, gold helmet: opening a chest in front of a piglin makes it angry.
#[test]
fn piglin_angered_by_opened_chest() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13chest", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, "item replace entity @s armor.head with minecraft:golden_helmet");
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("setblock {} {} {} minecraft:chest", x, y, z - 2));
    cmd(
        &s,
        &format!(
            "summon minecraft:piglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b,equipment:{{mainhand:{{id:\"minecraft:golden_sword\",count:1}}}}}}",
            p.pos[0] + 3.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let id = added(&s, &data, "minecraft:piglin");
    let mut hit = hit_within(&s, 3);
    assert!(!hit, "aggressive piglin before the chest is opened");
    s.link.send_use_item_on([x, y, z - 2], 1, [0.5, 1.0, 0.5], false, 1).unwrap();
    let mut angry = false;
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id: i, values }) if *i == id => angry |= aggressive(values),
            Event::Health { .. } => hit |= hurt(e),
            _ => {}
        }
        angry && hit
    });
    eprintln!("chest: piglin angry {angry}, player hit {hit}");
    assert!(angry, "the piglin does not react to the opened chest");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Creative: two hoglins fed crimson fungus produce a baby.
#[test]
fn hoglins_breed_with_crimson_fungus() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = pig_prep(&world, "f13breed", 1, &[("crimson_fungus", 8)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let mut ids = Vec::new();
    for dz in [-1.0, 1.0] {
        cmd(
            &s,
            &format!(
                "summon minecraft:hoglin {} {} {} {{PersistenceRequired:1b,IsImmuneToZombification:1b}}",
                p.pos[0] + 2.5,
                p.pos[1],
                p.pos[2] + dz
            ),
        );
        ids.push(added(&s, &data, "minecraft:hoglin"));
    }
    let hog = kind_id(&data, "minecraft:hoglin");
    // Third hoglin, then its data: the baby flag (index 16) of a growing animal.
    let mut born = None;
    let mut is_baby = |e: &Event| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == hog && !ids.contains(&a.id) => born = Some(a.id),
            Event::Entity(EntityEvent::Data { id, values }) if born == Some(*id) => {
                return values.iter().any(|v| matches!(v, (16, Meta::Bool(true))));
            }
            _ => {}
        }
        false
    };
    let mut baby = false;
    run_ticks(&s, 10, |_| {});
    for &id in &ids {
        s.link.send_interact(id, 0, [0.0, 0.5, 0.0], false).unwrap();
        // Under load these ticks can stretch: a baby born meanwhile counts.
        run_ticks(&s, 4, |e| baby |= is_baby(e));
    }
    if !baby {
        drain_until(&s, 20, |e| {
            baby |= is_baby(e);
            baby
        });
    }
    eprintln!("hoglin breeding: baby born {baby}");
    assert!(baby, "no baby hoglin");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Puts the prepared world `made` at `dest`, a folder that must not exist yet (a world named by
/// mistake is refused, never erased): copied beside it, as the temporary folder may stand on
/// another volume, then renamed in one step.
fn publish_demo_world(made: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    let mut name = dest.file_name().ok_or("no folder name")?.to_owned();
    name.push(".part");
    let part = dest.with_file_name(name);
    for p in [dest, &part] {
        if p.exists() {
            return Err(format!("{} already exists: give a folder that does not exist yet", p.display()));
        }
    }
    crate::tests::copy_dir(made, &part);
    std::fs::rename(&part, dest).map_err(|e| format!("{} -> {}: {e}", part.display(), dest.display()))
}

/// An existing destination is refused and keeps what it held; a free one receives the prepared
/// world with its subfolders.
#[test]
fn a_demo_world_never_replaces_an_existing_folder() {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-sim-piglins-demo-{}", std::process::id())));
    let world = |name: &str, content: &str| {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join("players")).unwrap();
        std::fs::write(dir.join("level.dat"), content).unwrap();
        dir
    };
    let (made, taken, free) = (world("made", "prepared"), world("taken", "kept"), root.join("free"));
    let read = |dir: &std::path::Path| std::fs::read_to_string(dir.join("level.dat")).unwrap();
    assert!(publish_demo_world(&made, &taken).is_err(), "an existing folder is refused");
    assert_eq!(read(&taken), "kept");
    publish_demo_world(&made, &free).unwrap();
    assert_eq!(read(&free), "prepared");
    assert!(free.join("players").is_dir(), "with its subfolders");
}

/// Piglin family demo world (`RUSTCRAFT_F13_PREP=<folder>`, which must not exist yet): piglins
/// (sword, crossbow, baby, brute), hoglins (adult, baby), zoglin, zombified piglins, immune to
/// zombification, without AI except `RUSTCRAFT_F13_AI`; creative player facing east.
#[test]
#[ignore]
fn prep_piglins_world() {
    let Ok(out) = std::env::var("RUSTCRAFT_F13_PREP") else { return };
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let mode = if std::env::var_os("RUSTCRAFT_F13_SURVIVAL").is_some() { 0 } else { 1 };
    let dir = pig_prep(&world, "f13prep", mode, &[("gold_ingot", 16), ("golden_helmet", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    let ai = if std::env::var_os("RUSTCRAFT_F13_AI").is_some() { 0 } else { 1 };
    let w = |dx: f64, dz: f64| (f64::from(x) + dx, f64::from(y), f64::from(z) + dz);
    let sword = ",equipment:{mainhand:{id:\"minecraft:golden_sword\",count:1}}";
    let xbow =
        ",equipment:{mainhand:{id:\"minecraft:crossbow\",count:1},head:{id:\"minecraft:golden_helmet\",count:1}}";
    let axe = ",equipment:{mainhand:{id:\"minecraft:golden_axe\",count:1}}";
    let mobs = [
        ("piglin", w(5.0, -3.0), sword.to_owned()),
        ("piglin", w(5.0, 0.0), xbow.to_owned()),
        ("piglin", w(4.0, 2.5), ",IsBaby:1b".to_owned()),
        ("piglin_brute", w(7.0, 4.0), axe.to_owned()),
        ("hoglin", w(9.0, -3.5), String::new()),
        ("hoglin", w(8.0, 0.5), ",Age:-24000".to_owned()),
        ("zoglin", w(11.0, 3.0), String::new()),
        ("zombified_piglin", w(12.0, -1.0), sword.to_owned()),
        ("zombified_piglin", w(10.5, 6.0), ",IsBaby:1b".to_owned()),
    ];
    for (k, (mx, my, mz), extra) in mobs {
        cmd(
            &s,
            &format!(
                "summon minecraft:{k} {mx} {my} {mz} {{PersistenceRequired:1b,IsImmuneToZombification:1b,NoAI:{ai}b,Rotation:[90f,0f]{extra}}}"
            ),
        );
    }
    cmd(&s, &format!("tp @s {} {} {} -90 15", f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5));
    // Every command above handled, then the mobs settled for a second and a half of game time.
    run_ticks(&s, 30, |_| {});
    s.link.disconnect();
    assert!(handle.closed_cleanly(), "the server panicked: world not exported");
    let out = std::path::PathBuf::from(out);
    publish_demo_world(&dir, &out).unwrap();
    eprintln!("piglin world prepared: {}", out.display());
}
