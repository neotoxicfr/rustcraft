//! F12 family end to end on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`, flat
//! map): summoned mobs; blaze bursts, shot and reflection of the ghast's ball, sword and
//! wither effect of the wither skeleton, strider placed on lava and chilled on grass, saddle,
//! mounting and boost with the stick, save.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::super::tests::{HANG_GUARD, drain_until, kind_id, prep, run_ticks, saved, server_time};
use crate::tests::{copy_dir, start_test, test_world};

/// Copy of the world, commands allowed.
fn neth_prep(world: &std::path::Path, tag: &str, mode: i32, items: &[(&str, i32)]) -> std::path::PathBuf {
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

/// The frozen world (`tick freeze`) runs `ticks` ticks and stops again; everything it sent
/// meanwhile goes to `seen`. Between two calls nothing moves, however long the machine takes.
fn step(s: &rc_client::Session, ticks: i64, mut seen: impl FnMut(&Event)) {
    let end = server_time(s, &mut seen) + ticks;
    cmd(s, &format!("tick step {ticks}"));
    let start = std::time::Instant::now();
    while server_time(s, &mut seen) < end {
        assert!(start.elapsed() < HANG_GUARD, "anti-hang guard: the world did not step (is it frozen?)");
    }
}

/// Id of the mob announced of this type (bounded wait).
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
    id.unwrap_or_else(|| panic!("{kind} not spawned"))
}

fn item_id(data: &rc_data::VersionData, name: &str) -> i32 {
    data.registry("minecraft:item").unwrap().entries.iter().position(|e| e == name).unwrap() as i32
}

/// Survival: a blaze at 6 blocks charges up (index 16), shoots small fireballs
/// (event 1018) that hurt the player: nothing else in the scene can.
#[test]
fn blaze_charges_and_shoots() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = neth_prep(&world, "f12blaze", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    // No other mob comes, and a ball that misses sets no fire around the player. The blaze keeps
    // its distance from a target it sees: no blow at contact (under 2 blocks).
    cmd(&s, "gamerule spawn_mobs false");
    cmd(&s, "gamerule mob_griefing false");
    cmd(&s, &format!("summon minecraft:blaze {} {} {} {{PersistenceRequired:1b}}", p.pos[0] + 6.0, p.pos[1], p.pos[2]));
    let b = added(&s, &data, "minecraft:blaze");
    let small = kind_id(&data, "minecraft:small_fireball");
    // Each small ball leaves with a random spread (blaze's random source, not seeded like in the
    // game): at 6 blocks, about one in three hits. Eight bursts of three leave a chance of the order
    // of one in five thousand of missing everything; the wait counts shots, not seconds
    // (under load the bursts space out), with a wide time bound.
    let (mut charged, mut shots, mut balls, mut hit, mut first) = (false, 0, 0, false, None);
    drain_until(&s, 90, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id, values }) if *id == b => {
                charged |= values.iter().any(|(i, v)| *i == 16 && matches!(v, Meta::Byte(1)));
            }
            Event::LevelEvent { kind: 1018, .. } => shots += 1,
            Event::Entity(EntityEvent::Add(a)) if a.kind == small => balls += 1,
            // Health really lost (20 at the start): the event also tells the hunger alone.
            Event::Health { health, .. } if *health < 20.0 => {
                hit = true;
                first.get_or_insert(shots);
            }
            _ => {}
        }
        (charged && shots >= 3 && balls >= 3 && hit) || shots >= 24
    });
    eprintln!("blaze: charged {charged}, {shots} shots, {balls} balls, player hit {hit} (at shot {first:?})");
    assert!(charged, "the blaze does not charge");
    assert!(shots >= 3 && balls >= 3, "no burst of three");
    assert!(hit, "the player is not hurt by the balls");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: a caged ghast at 15 blocks warns (1015), shoots (1016) a big ball; the player
/// reflects it with a hit while looking at the ghast: the ghast dies (1,000 damage).
#[test]
fn ghast_fireball_reflected() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = neth_prep(&world, "f12ghast", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    // The ghast flies at random (entity's random source, not seeded like in the game) and fast: it sometimes went
    // up to more than 4 blocks from the player (no more target, no shot) or moved away during the flight
    // of the reflected ball. It is therefore put in a glass cage, at its size (4 × 4 × 4, aligned on
    // the grid), front face pierced by a 3 × 3 hole on the line of fire: it sees the player, its
    // ball leaves the cage, the reflected ball goes back through the hole; it cannot get out.
    // At 15 blocks, the ball flies about ten ticks before being within hitting range: its
    // collision margin has finished growing (0.3 at the 8th tick). Reflected earlier, the margin, which still grows
    // by 0.05 per tick, can pass over the ball between two ticks, which then crosses
    // the ghast without touching it (game behavior, reproduced: `docs/quirks-to-reproduce.md`).
    let [px, py, pz] = [p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32];
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:glass hollow", px + 12, py, pz - 2, px + 17, py + 5, pz + 3));
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:air", px + 12, py + 2, pz - 1, px + 12, py + 4, pz + 1));
    // World frozen from here on, run tick by tick: the ball waits where it is while the player
    // aims and hits it, instead of flying on while this thread is suspended.
    cmd(&s, "tick freeze");
    cmd(&s, &format!("summon minecraft:ghast {} {} {} {{PersistenceRequired:1b}}", px + 15, py + 1, pz + 1));
    // Ghast position tracked along the announcements: it floats at random (entity's random source, not
    // seeded like in the game) and the player must aim where it IS at the time of the reflection, not where it
    // was at the shot; aiming at the old position made the ball miss one time in a few.
    let ghast = kind_id(&data, "minecraft:ghast");
    let track = |e: &Event, who: i32, at: &mut [f64; 3]| match e {
        Event::Entity(EntityEvent::Move(m)) if m.id == who => {
            if let Some(d) = &m.delta {
                *at = d.path(*at).end();
            }
        }
        Event::Entity(EntityEvent::Teleport(t)) if t.id == who => *at = t.pos,
        Event::Entity(EntityEvent::Sync(y)) if y.id == who => *at = y.path.end(),
        _ => {}
    };
    let big = kind_id(&data, "minecraft:fireball");
    let (mut found, mut warn, mut shot, mut ball) = (None, false, false, None);
    // 30 s of game at most. The shot comes 10 ticks after its warning: tick by tick from there.
    let mut ticks = 0;
    while ticks < 600 && ball.is_none() {
        let n = if warn { 1 } else { 5 };
        step(&s, n, |e| {
            if let Some((id, at)) = &mut found {
                track(e, *id, at);
            }
            match e {
                Event::LevelEvent { kind: 1015, .. } => warn = true,
                Event::LevelEvent { kind: 1016, .. } => shot = true,
                Event::Entity(EntityEvent::Add(a)) if a.kind == ghast => found = Some((a.id, a.pos)),
                Event::Entity(EntityEvent::Add(a)) if a.kind == big => ball = Some((a.id, a.pos, a.velocity)),
                _ => {}
            }
        });
        ticks += n;
    }
    let (gid, mut gpos) = found.expect("minecraft:ghast not spawned");
    eprintln!("ghast: warning {warn}, shot {shot}, ball {ball:?}, ghast at {gpos:?}, player at {:?}", p.pos);
    assert!(warn && shot, "the ghast does not shoot");
    let (ball, mut bpos, v) = ball.expect("big ball missing");
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let d = v.map(|c| c / l);
    let eye = p.pos[1] + 1.62;
    // Repeated hits until the ball comes within range (6 blocks, checked by the server;
    // velocity returned toward the ghast), the gaze turned before each hit toward the ghast's center
    // (2 blocks above its feet). Starting at 10 blocks, the ball then has at least 8 ticks.
    // One hit per tick of the frozen world, for 200 ticks at most, always at the ball where the
    // last tick left it. The events of the tick that sees it reflected already go to `after`.
    let mut seen = Vec::new();
    let mut after = |e: &Event, ball_at: [f64; 3], ghast_at: [f64; 3]| {
        match e {
            Event::Entity(EntityEvent::Motion { id, velocity }) if *id == ball => {
                seen.push(format!("velocity {velocity:?}"))
            }
            Event::Entity(EntityEvent::Remove(l)) if l.contains(&ball) => {
                seen.push(format!("ball removed at {ball_at:?}, ghast at {ghast_at:?}"))
            }
            Event::Entity(EntityEvent::Damage(rc_proto_v777::entity::DamageEvent { id, .. })) => seen.push(format!("hit {id}")),
            Event::Health { health, .. } => seen.push(format!("health {health}")),
            _ => {}
        }
        matches!(e, Event::Entity(EntityEvent::Event { id, event: 3 }) if *id == gid)
    };
    let (mut back, mut dead) = (false, false);
    for _ in 0..200 {
        if back {
            break;
        }
        let (dx, dy, dz) = (gpos[0] - p.pos[0], gpos[1] + 2.0 - eye, gpos[2] - p.pos[2]);
        let yaw = (-dx.atan2(dz)).to_degrees() as f32;
        let pitch = (-dy.atan2((dx * dx + dz * dz).sqrt())).to_degrees() as f32;
        s.link.send_move(rc_client::link::Move::Rot { yaw, pitch }, true, false).unwrap();
        s.link.send_attack(ball).unwrap();
        step(&s, 1, |e| {
            track(e, gid, &mut gpos);
            track(e, ball, &mut bpos);
            if back {
                dead |= after(e, bpos, gpos);
            } else if let Event::Entity(EntityEvent::Motion { id, velocity }) = e
                && *id == ball
                && velocity[0] * d[0] + velocity[1] * d[1] + velocity[2] * d[2] < 0.0
            {
                back = true;
            }
        });
    }
    eprintln!("ball reflected: {back} at {bpos:?}, ghast at {gpos:?}");
    // Its flight back: 5 s of game at most.
    for _ in 0..100 {
        if dead {
            break;
        }
        step(&s, 1, |e| {
            track(e, ball, &mut bpos);
            track(e, gid, &mut gpos);
            dead |= after(e, bpos, gpos);
        });
    }
    eprintln!("ghast killed by its reflected ball: {dead}; {seen:?}");
    assert!(dead, "ball not reflected onto the ghast");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: the wither skeleton spawns with a stone sword and applies the wither effect to the player.
#[test]
fn wither_skeleton_sword_and_wither() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = neth_prep(&world, "f12wsk", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, &format!("summon minecraft:wither_skeleton {} {} {}", p.pos[0] + 3.0, p.pos[1], p.pos[2]));
    let w = added(&s, &data, "minecraft:wither_skeleton");
    let sword = item_id(&data, "minecraft:stone_sword");
    let wither = data.registry("minecraft:mob_effect").unwrap().entries.iter().position(|e| e == "minecraft:wither");
    let (mut armed, mut effect) = (false, false);
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Equipment { id, slots }) if *id == w => {
                armed |= slots.iter().any(|(k, st)| *k == 0 && st.as_ref().is_some_and(|st| st.item == sword));
            }
            Event::Entity(EntityEvent::Effect { effect: ef, duration, .. }) => {
                effect |= Some(*ef as usize) == wither && *duration > 150;
            }
            _ => {}
        }
        armed && effect
    });
    eprintln!("wither skeleton: sword {armed}, wither effect {effect}");
    assert!(armed, "no stone sword");
    assert!(effect, "no wither effect");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Creative: a strider dropped above a lava pool, its AI running, lands on the lava, stays there
/// (bottom at the half cell) and warms up; another on grass stays chilled (index 19). Save: ghast
/// (power), wither skeleton (base damage 4), strider (locked age).
#[test]
fn strider_on_lava_and_saved() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = neth_prep(&world, "f12strider", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:lava", x + 3, y - 1, z - 3, x + 9, y - 1, z + 3));
    run_ticks(&s, 6, |_| {});
    // Glass shell around the middle of the pool: 3 × 3 cells of lava inside, which the strider
    // cannot leave.
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:glass outline", x + 4, y - 2, z - 2, x + 8, y + 3, z + 2));
    let lx = f64::from(x) + 6.5;
    let lz = f64::from(z) + 0.5;
    // 1.5 blocks above the lava, chilled in the air.
    cmd(&s, &format!("summon minecraft:strider {lx} {} {lz} {{PersistenceRequired:1b}}", f64::from(y) + 1.0));
    cmd(
        &s,
        &format!("summon minecraft:strider {} {} {} {{PersistenceRequired:1b}}", p.pos[0] - 3.0, p.pos[1], p.pos[2]),
    );
    cmd(
        &s,
        &format!(
            "summon minecraft:ghast {} {} {} {{PersistenceRequired:1b,ExplosionPower:3b,NoAI:1b}}",
            p.pos[0],
            p.pos[1] + 12.0,
            p.pos[2] + 10.0
        ),
    );
    // Without a compound: finalized (sword, base damage 4).
    cmd(&s, &format!("summon minecraft:wither_skeleton {} {} {}", p.pos[0] - 2.0, p.pos[1], p.pos[2] - 3.0));
    // Values taken by index 19 of the strider above the lava, then of the one on grass.
    let strider = kind_id(&data, "minecraft:strider");
    let mut ids = [None; 2];
    let mut chilled = [Vec::new(), Vec::new()];
    drain_until(&s, 4, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == strider => {
                ids[usize::from((a.pos[0] - lx).abs() > 1.5)] = Some(a.id);
            }
            Event::Entity(EntityEvent::Data { id, values }) => {
                for (k, _) in ids.iter().enumerate().filter(|(_, of)| **of == Some(*id)) {
                    chilled[k].extend(values.iter().filter_map(|v| match v {
                        (19, Meta::Bool(on)) => Some(*on),
                        _ => None,
                    }));
                }
            }
            _ => {}
        }
        false
    });
    eprintln!("striders {ids:?}, chilled: above the lava then on it {:?}, on grass {:?}", chilled[0], chilled[1]);
    assert_eq!(chilled[1].last(), Some(&true), "the strider on grass is not cold");
    assert!(chilled[0].contains(&true), "the strider above the lava was never cold");
    assert_eq!(chilled[0].last(), Some(&false), "the strider on the lava did not warm up");
    s.link.disconnect();
    handle.wait();
    let mut all = Vec::new();
    for cx in (x >> 4) - 1..=(x >> 4) + 1 {
        for cz in (z >> 4) - 1..=(z >> 4) + 1 {
            all.extend(saved(&dir, cx, cz));
        }
    }
    let find =
        |id: &str| all.iter().filter(|e| e.get("id").and_then(Nbt::as_str) == Some(id)).cloned().collect::<Vec<_>>();
    let striders = find("minecraft:strider");
    let lava_one = striders
        .iter()
        .filter_map(|e| crate::nbtio::f64s::<3>(e.get("Pos")))
        .find(|q| (q[0] - lx).abs() < 1.5 && (q[2] - lz).abs() < 1.5)
        .expect("lava strider saved");
    eprintln!("lava strider: y {:.4} (surface {})", lava_one[1], f64::from(y) - 0.5);
    assert!((lava_one[1] - (f64::from(y) - 0.5)).abs() < 1.0e-3, "the strider sinks or floats");
    assert!(striders.iter().all(|e| crate::nbtio::int(e, "AgeLocked").is_some()), "AgeLocked absent");
    let ghast = find("minecraft:ghast");
    assert!(ghast.iter().any(|e| crate::nbtio::int(e, "ExplosionPower") == Some(3)), "ghast power lost");
    let wsk = find("minecraft:wither_skeleton");
    let base = wsk.first().and_then(|e| {
        crate::nbtio::list(e.get("attributes"))
            .iter()
            .find(|a| a.get("id").and_then(Nbt::as_str) == Some("minecraft:attack_damage"))
            .and_then(|a| a.get("base").cloned())
    });
    eprintln!("wither skeleton: base damage {base:?}");
    assert!(matches!(base, Some(Nbt::Double(b)) if b == 4.0), "wither skeleton base damage");
    let _ = std::fs::remove_dir_all(&dir);
}

/// On a new flat world (no test world needed), tick by tick: a strider dropped 1.5 blocks above
/// lava, its AI running, is chilled in the air, lands on the lava with its bottom at the half cell,
/// warms up and stays there. Sabotage verified (failure): the lava without its collision shape,
/// then the cold computed without looking at the lava.
#[test]
fn a_strider_lands_on_lava_and_warms_up() {
    let (mut p, _dir) = crate::tests_g3f13::open("strider-lava");
    p.s.pos = [100.5, -60.0, 0.5];
    // Glass walls around 3 × 3 cells of lava, flush with the ground.
    p.run("fill 6 -61 6 10 -57 10 minecraft:glass\nfill 7 -60 7 9 -57 9 minecraft:air\nfill 7 -61 7 9 -61 9 minecraft:lava\n");
    let m = p.s.new_mob(super::super::species::Kind::Strider, [8.5, -59.0, 8.5], 0.0);
    let id = m.id;
    p.s.add_mob(m);
    let mut seen = Vec::new();
    for _ in 0..200 {
        p.s.game_tick();
        p.s.tick += 1;
        let m = p.s.mob_ref(id).expect("strider");
        seen.push((m.pos()[1], m.neth.suffocating));
    }
    assert!(seen[0].1, "warm in the air");
    let landed = seen.iter().position(|(y, _)| *y == -60.5).expect("never on the lava's surface");
    assert!(landed < 20, "landed after {landed} ticks");
    let astray = seen[landed + 1..].iter().find(|s| **s != (-60.5, false));
    assert_eq!(astray, None, "it left the surface or stayed cold");
}

/// Survival: saddled strider on lava, mounted (passengers), boost with the stick (index 18 > 0,
/// stick worn by one point).
#[test]
fn strider_ride_and_boost() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = neth_prep(&world, "f12ride", 0, &[("saddle", 1), ("warped_fungus_on_a_stick", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:lava", x + 2, y - 1, z - 3, x + 8, y - 1, z + 3));
    run_ticks(&s, 6, |_| {});
    cmd(
        &s,
        &format!(
            "summon minecraft:strider {} {} {} {{PersistenceRequired:1b}}",
            f64::from(x) + 2.5,
            f64::from(y) - 0.5,
            p.pos[2]
        ),
    );
    let st = added(&s, &data, "minecraft:strider");
    run_ticks(&s, 6, |_| {});
    s.link.send_carried_item(0).unwrap();
    run_ticks(&s, 4, |_| {});
    s.link.send_interact(st, 0, [0.0, 0.8, 0.0], false).unwrap();
    let saddled = drain_until(
        &s,
        3,
        |e| matches!(e, Event::Entity(EntityEvent::Equipment { id, slots }) if *id == st && slots.iter().any(|(k, _)| *k == 7)),
    );
    eprintln!("saddled strider: {saddled}");
    assert!(saddled, "saddle not placed");
    s.link.send_carried_item(1).unwrap();
    run_ticks(&s, 4, |_| {});
    s.link.send_interact(st, 0, [0.0, 0.8, 0.0], false).unwrap();
    let ridden = drain_until(
        &s,
        3,
        |e| matches!(e, Event::Entity(EntityEvent::Passengers { vehicle, passengers }) if *vehicle == st && !passengers.is_empty()),
    );
    eprintln!("mounted strider: {ridden}");
    assert!(ridden, "strider not mounted");
    // One tick for the strider to see the stick in hand, then boost (counted in ticks: under
    // load, a 300 ms sleep can cover none).
    run_ticks(&s, 6, |_| {});
    s.link.send_use_item(0, 9, 0.0, 0.0).unwrap();
    let mut boost = 0;
    drain_until(&s, 3, |e| {
        if let Event::Entity(EntityEvent::Data { id, values }) = e
            && *id == st
        {
            for (i, v) in values {
                if let (18, Meta::Int(t)) = (*i, v) {
                    boost = *t;
                }
            }
        }
        boost > 0
    });
    eprintln!("boost: {boost} ticks");
    assert!((140..=980).contains(&boost), "no boost");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// World `dir` moved to `out`, which must not exist: a world already there is left as it is. Copied
/// next to `out` first (the temporary folder may be on another drive), then renamed at once.
fn publish_world(dir: &std::path::Path, out: &std::path::Path) -> std::io::Result<()> {
    if out.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} exists", out.display())));
    }
    let mut name = out.file_name().unwrap_or_default().to_owned();
    name.push(format!(".rc-prep-{}", std::process::id()));
    let near = rc_testdata::scratch(out.with_file_name(name));
    copy_dir(dir, &near);
    std::fs::rename(&near, out)
}

/// A prepared world never replaces one already at its destination. Fails on the code before (the
/// folder there was erased).
#[test]
fn a_prepared_world_replaces_nothing() {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-sim-f12publish-{}", std::process::id())));
    let (made, out) = (root.join("made"), root.join("saves").join("World"));
    std::fs::create_dir_all(made.join("data")).unwrap();
    std::fs::write(made.join("data").join("new"), "new").unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("level.dat"), "old").unwrap();
    let refused = publish_world(&made, &out).expect_err("an existing world was replaced");
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(out.join("level.dat")).unwrap(), "old", "the world there changed");
    std::fs::remove_dir_all(&out).unwrap();
    publish_world(&made, &out).expect("free destination");
    assert_eq!(std::fs::read_to_string(out.join("data").join("new")).unwrap(), "new");
    assert_eq!(std::fs::read_dir(root.join("saves")).unwrap().count(), 1, "a temporary folder was left");
}

/// F12 demo world (`RUSTCRAFT_F12_PREP`, a folder that does not exist yet): lava pool, striders
/// (one saddled), blaze, ghast and wither skeleton without AI, creative player, gaze toward the
/// east.
#[test]
#[ignore]
fn prep_f12_world() {
    let Some(out) = std::env::var_os("RUSTCRAFT_F12_PREP").map(std::path::PathBuf::from) else { return };
    assert!(!out.exists(), "{} exists: left as it is, choose another folder", out.display());
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = neth_prep(&world, "f12prep", 1, &[("warped_fungus_on_a_stick", 1), ("saddle", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:lava", x + 3, y - 1, z - 4, x + 9, y - 1, z + 4));
    let ai = if std::env::var_os("RUSTCRAFT_F12_AI").is_some() { 0 } else { 1 };
    let w = |dx: f64, dy: f64, dz: f64| (f64::from(x) + dx, f64::from(y) + dy, f64::from(z) + dz);
    let mobs = [
        ("strider", w(5.5, -0.5, -2.0), ",equipment:{saddle:{id:\"minecraft:saddle\",count:1}}"),
        ("strider", w(7.5, -0.5, 1.5), ",Age:-24000"),
        ("strider", w(3.0, 0.0, 6.0), ""),
        ("blaze", w(12.0, 1.0, -4.0), ""),
        ("wither_skeleton", w(12.0, 0.0, 3.0), ""),
        ("ghast", w(20.0, 4.0, -2.0), ""),
    ];
    for (k, (mx, my, mz), extra) in mobs {
        cmd(
            &s,
            &format!(
                "summon minecraft:{k} {mx} {my} {mz} {{PersistenceRequired:1b,NoAI:{ai}b,Rotation:[90f,0f]{extra}}}"
            ),
        );
    }
    cmd(&s, &format!("tp @s {} {} {} -90 20", f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5));
    // Every command carried out: the mobs announced, the player moved.
    let mut missing: Vec<i32> = mobs.iter().map(|(k, ..)| kind_id(&data, &format!("minecraft:{k}"))).collect();
    let mut moved = false;
    drain_until(&s, 30, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) => {
                if let Some(i) = missing.iter().position(|k| *k == a.kind) {
                    missing.swap_remove(i);
                }
            }
            Event::Teleport(_) => moved = true,
            _ => {}
        }
        missing.is_empty() && moved
    });
    assert!(missing.is_empty() && moved, "mobs not announced (types {missing:?}), player moved: {moved}");
    s.link.disconnect();
    handle.wait();
    publish_world(&dir, &out).expect("world not published");
    eprintln!("F12 world prepared: {}", out.display());
}
