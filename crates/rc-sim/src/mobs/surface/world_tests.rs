//! Surface animals end to end. On a new flat world stepped tick by tick on the test thread (same draws
//! on every run): eggs, rabbit leaps, bat taking flight, parrot tamed then killed by cookie,
//! mooshroom (stew, shearing into a cow), bear that rears up and strikes, suffocation. On a copy of
//! the test world (`RUSTCRAFT_SOLO_WORLD`, flat map): parrot on the shoulder, save.

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::super::species::Kind;
use super::super::tests::{
    allow_commands, chunks_around, drain_until, kind_id, prep, run_ticks, saved, spawn_egg, wait_chunks,
};
use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::tests::{start_test, test_world};
use crate::tests_g3f13::{finish, open};

fn item_id(data: &rc_data::VersionData, name: &str) -> i32 {
    data.registry("minecraft:item").unwrap().entries.iter().position(|e| e == name).unwrap() as i32
}

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

/// Fills the hotbar from its first slot (slot 36 of the inventory menu).
fn hotbar(p: &mut Probe, items: &[(&str, i32)]) {
    for (i, &(id, count)) in items.iter().enumerate() {
        p.s.slots[36 + i] = Some(Stack { id: format!("minecraft:{id}"), count, components: None });
    }
}

/// New flat world whose chunks around the player are known to the client (mobs are announced only
/// there).
fn scene(tag: &str) -> (Probe, std::path::PathBuf) {
    let (mut p, dir) = open(tag);
    p.s.sent.extend(chunks_around(p.s.pos, 2));
    (p, dir)
}

/// One tick: the packets sent by the client, the world, then the events the client receives. Each
/// packet is handled at a known tick, so the draws (`rng::test_seed`) are the same on every run,
/// whatever the load of the machine.
fn step(p: &mut Probe) -> Vec<Event> {
    while let Ok(packet) = p.s.peer.packets.try_recv() {
        p.s.dispatch_packet(&packet);
    }
    p.s.game_tick();
    p.s.tick += 1;
    p.take_events()
}

/// Ticks until an event satisfies `f`, `ticks` at most; `f` sees every event of each tick.
fn step_until(p: &mut Probe, ticks: i32, mut f: impl FnMut(&Event) -> bool) -> bool {
    (0..ticks).any(|_| step(p).iter().filter(|e| f(e)).count() > 0)
}

/// Uses the spawn egg of hotbar slot `slot` on the ground `dx` blocks east of the player; returns
/// the identifier of the announced mob.
fn use_egg(p: &mut Probe, dx: i32, slot: i16, kind: &str) -> i32 {
    let [x, y, z] = p.s.pos.map(|v| v.floor() as i32);
    p.session.link.send_carried_item(slot).unwrap();
    p.session.link.send_use_item_on([x + dx, y - 1, z], 1, [0.5, 1.0, 0.5], false, 1).unwrap();
    announced(p, kind)
}

/// Identifier of the next mob of this kind announced to the client.
fn announced(p: &mut Probe, kind: &str) -> i32 {
    let k = kind_id(&p.s.data, kind);
    let mut id = None;
    step_until(p, 2, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e
            && a.kind == k
        {
            id = Some(a.id);
        }
        id.is_some()
    });
    id.unwrap_or_else(|| panic!("{kind} did not appear"))
}

/// Creative: the rabbit leaps (event 1) and moves; the bat takes flight
/// (level event 1025, rest flag cleared) and flies.
#[test]
fn rabbit_hops_bat_flies() {
    let (mut p, dir) = scene("rabbitbat");
    p.s.game_mode = 1;
    hotbar(&mut p, &[("rabbit_spawn_egg", 1), ("bat_spawn_egg", 1)]);
    let rabbit = use_egg(&mut p, 3, 0, "minecraft:rabbit");
    let bat = use_egg(&mut p, -3, 1, "minecraft:bat");
    let (mut hops, mut rmoves, mut woke, mut bat_awake, mut bmoves) = (0, 0, false, false, 0);
    // The rabbit leaps only while strolling (about one start in 120 ticks): a minute of play.
    step_until(&mut p, 1200, |e| {
        match e {
            Event::Entity(EntityEvent::Event { id, event: 1 }) if *id == rabbit => hops += 1,
            Event::Entity(EntityEvent::Move(m)) if m.id == rabbit && m.delta.is_some() => rmoves += 1,
            Event::Entity(EntityEvent::Move(m)) if m.id == bat && m.delta.is_some() => bmoves += 1,
            Event::LevelEvent { kind: 1025, .. } => woke = true,
            Event::Entity(EntityEvent::Data { id, values })
                if *id == bat && values.iter().any(|(i, v)| *i == 16 && *v == Meta::Byte(0)) =>
            {
                bat_awake = true;
            }
            _ => {}
        }
        hops >= 3 && rmoves >= 3 && bmoves >= 10
    });
    eprintln!("rabbit: {hops} leaps, {rmoves} moves; bat: 1025 {woke}, wake {bat_awake}, {bmoves} moves");
    assert!(hops >= 3 && rmoves >= 3, "the rabbit does not leap");
    // Wake (1025, flag 16) on the first tick, before the announcement: only flight is checked.
    assert!(bmoves >= 10, "the bat does not fly");
    finish(p, dir);
}

/// Glass cell of every other block around `(x, y, z)` (four walls and a roof):
/// a parrot locked in no longer wanders out of range, whatever its random.
fn glass_cell(x: i32, y: i32, z: i32) -> Vec<String> {
    let g = "minecraft:glass";
    vec![
        format!("fill {} {y} {} {} {} {} {g}", x - 1, z - 1, x + 1, y + 1, z - 1),
        format!("fill {} {y} {} {} {} {} {g}", x - 1, z + 1, x + 1, y + 1, z + 1),
        format!("fill {} {y} {z} {} {} {z} {g}", x - 1, x - 1, y + 1),
        format!("fill {} {y} {z} {} {} {z} {g}", x + 1, x + 1, y + 1),
        format!("fill {} {} {} {} {} {} {g}", x - 1, y + 2, z - 1, x + 1, y + 2, z + 1),
    ]
}

/// Survival: seeds until taming (event 7, one chance in 10 per seed), each refusal announced
/// (event 6), then deadly cookie (event 3). The parrot is locked in a glass cell two blocks from
/// the player (the interaction with an entity only looks at distance).
#[test]
fn parrot_tamed_then_cookie() {
    let (mut p, dir) = scene("parrotcookie");
    hotbar(&mut p, &[("wheat_seeds", 64), ("cookie", 1)]);
    for c in glass_cell(2, -60, 0) {
        cmd(&mut p, &c);
    }
    cmd(&mut p, "summon minecraft:parrot 2.5 -60 0.5");
    let id = announced(&mut p, "minecraft:parrot");
    p.session.link.send_carried_item(0).unwrap();
    let (mut tamed, mut tries, mut refused) = (false, 0, 0);
    while !tamed && tries < 60 {
        tries += 1;
        p.session.link.send_interact(id, 0, [0.0, 0.5, 0.0], false).unwrap();
        for e in step(&mut p) {
            match e {
                Event::Entity(EntityEvent::Event { id: i, event: 6 }) if i == id => refused += 1,
                Event::Entity(EntityEvent::Event { id: i, event: 7 }) if i == id => tamed = true,
                _ => {}
            }
        }
    }
    eprintln!("parrot tamed: {tamed} after {tries} seeds ({refused} refusals)");
    assert!(tamed, "parrot not tamed");
    assert_eq!(refused, tries - 1, "every seed before the last refused");
    p.session.link.send_carried_item(1).unwrap();
    p.session.link.send_interact(id, 0, [0.0, 0.5, 0.0], false).unwrap();
    let dead =
        step_until(&mut p, 2, |e| matches!(e, Event::Entity(EntityEvent::Event { id: i, event: 3 }) if *i == id));
    assert!(dead, "the cookie did not kill the parrot");
    finish(p, dir);
}

/// Survival: bowl → mushroom stew; shears → a cow appears, five red mushrooms on the ground.
#[test]
fn mooshroom_stew_and_shear() {
    use rc_proto_v777::item::Inventory;
    let (mut p, dir) = scene("mooshroom");
    hotbar(&mut p, &[("mooshroom_spawn_egg", 1), ("bowl", 1), ("shears", 1)]);
    let id = use_egg(&mut p, 2, 0, "minecraft:mooshroom");
    p.session.link.send_carried_item(1).unwrap();
    p.session.link.send_interact(id, 0, [0.0, 0.5, 0.0], false).unwrap();
    let stew = item_id(&p.s.data, "minecraft:mushroom_stew");
    let got = step_until(
        &mut p,
        2,
        |e| matches!(e, Event::Inventory(Inventory::Slot { stack: Some(st), .. }) if st.item == stew),
    );
    assert!(got, "no stew");
    p.session.link.send_carried_item(2).unwrap();
    p.session.link.send_interact(id, 0, [0.0, 0.5, 0.0], false).unwrap();
    let (cow, item) = (kind_id(&p.s.data, "minecraft:cow"), kind_id(&p.s.data, "minecraft:item"));
    let mushroom = item_id(&p.s.data, "minecraft:red_mushroom");
    let (mut cow_id, mut cow_variant, mut gone) = (None, None, false);
    // Item entities announced, and what each one holds.
    let (mut dropped, mut held) = (Vec::new(), Vec::new());
    step_until(&mut p, 2, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == cow => cow_id = Some(a.id),
            Event::Entity(EntityEvent::Add(a)) if a.kind == item => dropped.push(a.id),
            Event::Entity(EntityEvent::Data { id, values }) => {
                for (i, v) in values {
                    match (*i, v) {
                        (18, Meta::Variant(n, _)) if Some(*id) == cow_id => cow_variant = Some(*n),
                        (8, Meta::Item(Some(st))) if dropped.contains(id) => held.push((st.item, st.count)),
                        _ => {}
                    }
                }
            }
            Event::Entity(EntityEvent::Remove(ids)) if ids.contains(&id) => gone = true,
            _ => {}
        }
        false
    });
    assert!(cow_id.is_some() && gone, "incomplete shearing: cow {cow_id:?}, mooshroom removed {gone}");
    assert_eq!(dropped.len(), 5, "item entities");
    assert_eq!(held, [(mushroom, 1); 5], "five red mushrooms, one per item entity");
    // The cow resulting from shearing is "temperate", the default value: never announced (like
    // the game); another variant would be.
    assert_eq!(cow_variant, None, "cow variant announced (expected: temperate by default)");
    finish(p, dir);
}

/// Survival: the hit bear retaliates; it is reared up (data 18) when its first blow lands (it
/// starts out of reach, and rears up for the last 10 ticks before a blow).
#[test]
fn polar_bear_stands_and_hits() {
    let (mut p, dir) = scene("polarbear");
    hotbar(&mut p, &[("polar_bear_spawn_egg", 1), ("wooden_sword", 1)]);
    let id = use_egg(&mut p, 3, 0, "minecraft:polar_bear");
    p.session.link.send_carried_item(1).unwrap();
    p.session.link.send_attack(id).unwrap();
    // The blow lowers the bear in the same tick: its posture is the one known at the tick before.
    let (mut reared, mut reared_at_blow) = (false, None);
    for _ in 0..300 {
        let before = reared;
        for e in step(&mut p) {
            match e {
                Event::Entity(EntityEvent::Data { id: i, values }) if i == id => {
                    if let Some((_, Meta::Bool(up))) = values.iter().find(|(k, _)| *k == 18) {
                        reared = *up;
                    }
                }
                Event::Health { health, .. } if health < 20.0 => reared_at_blow = Some(before),
                _ => {}
            }
        }
        if reared_at_blow.is_some() {
            break;
        }
    }
    assert_eq!(reared_at_blow, Some(true), "first blow (none: the bear does not retaliate), bear reared up");
    finish(p, dir);
}

/// Survival: a tamed parrot placed on the player perches on it (player data 19),
/// saved in the player file (`ShoulderEntityLeft`).
///
/// The parrot can only perch after 100 ticks, and its wandering (entity random, not
/// seeded, as in the game) sometimes takes it away from the player during this delay: the player and it
/// therefore share a glass cell of every other block, where their boxes necessarily overlap,
/// whatever the draw.
#[test]
fn parrot_lands_on_shoulder() {
    use super::super::tests::move_player;
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "f02shoulder", 0, "peaceful", &[]);
    allow_commands(&dir);
    let (x, z) = (230.5, 230.5);
    move_player(&dir, [x, -59.0, z]);
    let owner = rc_client::offline_uuid("AgentSolo");
    let Nbt::IntArray(o) = crate::nbtio::uuid_nbt(owner) else { unreachable!() };
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    // The player announces they are on the ground (condition to carry a parrot).
    s.link.send_move(rc_client::link::Move::Pos { pos: p.pos }, true, false).unwrap();
    // Cell (230, 230) on y −59..−58: four walls and a roof, then the parrot inside
    // (commands processed in order: the cell exists before its spawn).
    wait_chunks(&s, &chunks_around(p.pos, 1));
    let mut cmds = glass_cell(230, -59, 230);
    cmds.push(format!("summon minecraft:parrot {x} -59 {z} {{Owner:[I;{},{},{},{}]}}", o[0], o[1], o[2], o[3]));
    for c in cmds {
        s.link.send_command(&c).unwrap();
    }
    let mut perched = false;
    let mut refused_cmds = Vec::new();
    drain_until(&s, 15, |e| {
        if let Event::Chat { component, .. } = e
            && component.style.color == Some(0xFF5555)
        {
            refused_cmds.push(format!("{component:?}"));
        }
        if let Event::Entity(EntityEvent::Data { values, .. }) = e
            && values.iter().any(|(i, v)| *i == 19 && matches!(v, Meta::OptionalInt(Some(_))))
        {
            perched = true;
        }
        perched
    });
    eprintln!("parrot on the shoulder: {perched}");
    assert!(refused_cmds.is_empty(), "cell refused: {refused_cmds:?}");
    assert!(perched, "the parrot does not perch");
    s.link.disconnect();
    handle.wait();
    let _ = p;
    let pf = dir.join("players").join("data").join(format!("{}.dat", crate::nbtio::uuid_text(owner)));
    let pl = crate::nbtio::read_dat(&pf).unwrap();
    let left = pl.get("ShoulderEntityLeft").expect("shoulder saved");
    assert_eq!(left.get("id").and_then(Nbt::as_str), Some("minecraft:parrot"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Demo world (`RUSTCRAFT_SURFACE_MOB_DEMO=<folder to create>`): the seven species in front of the
/// player (facing south), creative, for a client screenshot in singleplayer; motionless, unless
/// `RUSTCRAFT_SURFACE_MOB_DEMO_AI` is set.
#[test]
#[ignore]
fn prepare_surface_mob_demo_world() {
    let Ok(dir) = std::env::var("RUSTCRAFT_SURFACE_MOB_DEMO") else { return };
    let Some(world) = test_world() else { return };
    let dir = std::path::PathBuf::from(dir);
    // Never erased: it could be the test world itself.
    assert!(!dir.exists(), "{} already exists: remove it or choose another folder", dir.display());
    let made = prep(&world, "f02prep", 1, "normal", &[("wheat_seeds", 64), ("bowl", 1), ("shears", 1)]);
    // Player at the center of the zone, facing south; mobs in an arc at 4..7 blocks.
    let (x, z) = (230.5, 230.5);
    for e in std::fs::read_dir(made.join("players").join("data")).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("dat") {
            continue;
        }
        let mut pl = crate::nbtio::read_dat(&p).unwrap();
        crate::nbtio::set(&mut pl, "Pos", Nbt::List([x, -59.0, z].iter().map(|&v| Nbt::Double(v)).collect()));
        crate::nbtio::set(&mut pl, "Rotation", Nbt::List(vec![Nbt::Float(0.0), Nbt::Float(15.0)]));
        std::fs::write(&p, crate::nbtio::gzip(&crate::nbtio::encode_root(&pl))).unwrap();
    }
    let ai = |extra: Vec<(String, Nbt)>| {
        let mut v = vec![
            ("NoAI".to_owned(), Nbt::Byte(i8::from(std::env::var_os("RUSTCRAFT_SURFACE_MOB_DEMO_AI").is_none()))),
            ("Rotation".to_owned(), Nbt::List(vec![Nbt::Float(180.0), Nbt::Float(0.0)])),
        ];
        v.extend(extra);
        v
    };
    use super::super::tests::{inject, mob_nbt};
    inject(
        &made,
        &[
            mob_nbt("rabbit", [x - 3.0, -59.0, z + 5.0], ai(vec![("RabbitType".into(), Nbt::Int(1))])),
            mob_nbt("mooshroom", [x - 1.5, -59.0, z + 6.5], ai(vec![("Type".into(), Nbt::String("brown".into()))])),
            mob_nbt("bat", [x, -57.0, z + 5.0], ai(vec![("BatFlags".into(), Nbt::Byte(0))])),
            mob_nbt("ocelot", [x + 1.5, -59.0, z + 5.0], ai(Vec::new())),
            mob_nbt("polar_bear", [x + 3.5, -59.0, z + 7.0], ai(Vec::new())),
            mob_nbt("turtle", [x - 3.5, -59.0, z + 7.5], ai(Vec::new())),
            mob_nbt("parrot", [x + 0.5, -59.0, z + 3.5], ai(vec![("Variant".into(), Nbt::Int(2))])),
        ],
    );
    // Copied, not renamed: the folder may be on another drive than the temporary one.
    crate::tests::copy_dir(&made, &dir);
    eprintln!("world prepared: {}", dir.display());
}

/// Creative: turtle, ocelot, parrot saved with their own fields.
#[test]
fn turtle_ocelot_parrot_saved() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(
        &world,
        "f02save",
        1,
        "normal",
        &[("turtle_spawn_egg", 1), ("ocelot_spawn_egg", 1), ("parrot_spawn_egg", 1)],
    );
    allow_commands(&dir); // `run_ticks`
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    // Chunks loaded before aiming at the ground.
    wait_chunks(&s, &chunks_around(p.pos, 1));
    let _ = spawn_egg(&s, &data, p.pos, 3, 0, "minecraft:turtle", 2);
    let _ = spawn_egg(&s, &data, p.pos, -3, 1, "minecraft:ocelot", 3);
    let _ = spawn_egg(&s, &data, p.pos, 4, 2, "minecraft:parrot", 4);
    run_ticks(&s, 60, |_| {});
    s.link.disconnect();
    handle.wait();
    let (cx, cz) = ((p.pos[0].floor() as i32) >> 4, (p.pos[2].floor() as i32) >> 4);
    let all: Vec<Nbt> = (cx - 1..=cx + 1)
        .flat_map(|x| (cz - 1..=cz + 1).map(move |z| (x, z)))
        .flat_map(|(x, z)| saved(&dir, x, z))
        .collect();
    let find = |n: &str| all.iter().find(|e| e.get("id").and_then(Nbt::as_str) == Some(n)).cloned();
    let t = find("minecraft:turtle").expect("turtle saved");
    assert!(matches!(t.get("home_pos"), Some(Nbt::IntArray(a)) if a.len() == 3));
    let o = find("minecraft:ocelot").expect("ocelot saved");
    assert!(o.get("Trusting").is_some());
    let pa = find("minecraft:parrot").expect("parrot saved");
    assert!(pa.get("Variant").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Suffocation (the suffocation test then the "inside a wall" test): glass, leaves and grates never
/// suffocate; stone, soul sand (not full) or a retracted piston do.
#[test]
fn suffocating_blocks_follow_the_game() {
    let (p, dir) = open("suffocblocks");
    let s = &p.s;
    let st = |n: &str| s.default_state(n);
    for (name, want) in [
        ("minecraft:stone", true),
        ("minecraft:glass", false),
        ("minecraft:glass_pane", false),
        ("minecraft:red_stained_glass", false),
        ("minecraft:tinted_glass", false),
        ("minecraft:oak_leaves", false),
        ("minecraft:copper_grate", false),
        ("minecraft:soul_sand", true),
        ("minecraft:mud", true),
        ("minecraft:oak_slab", false),
        ("minecraft:ice", true),
    ] {
        assert_eq!(s.suffocating(st(name)), want, "{name}");
    }
    let piston = st("minecraft:piston");
    assert!(s.suffocating(piston));
    assert!(!s.suffocating(s.view().set_bool(piston, PropKey::Extended, true)));
    finish(p, dir);
}

/// A parrot whose eyes touch a pane does not suffocate, one inside stone does. Any collision at eye
/// height used to suffocate mobs, panes included (a parrot that appeared in a pane died in it
/// within a few seconds; in the game, it frees itself).
#[test]
fn parrot_in_a_pane_does_not_suffocate() {
    let (mut p, dir) = open("suffocpane");
    for (x, block) in [(4, "glass_pane"), (8, "stone")] {
        cmd(&mut p, &format!("setblock {x} -60 0 minecraft:{block}"));
        cmd(&mut p, &format!("summon minecraft:parrot {x}.5 -60 0.5 {{NoAI:1b,PersistenceRequired:1b}}"));
    }
    for _ in 0..20 {
        step(&mut p);
    }
    let parrot = |x: f64| p.s.mobs.of_kind(Kind::Parrot).find(|m| m.pos()[0] == x).expect("parrot");
    let eyes = [4.5, parrot(4.5).eye_y(), 0.5];
    let eye_box = rc_physics::Aabb { min: eyes.map(|v| v - 1.0e-3), max: eyes.map(|v| v + 1.0e-3) };
    assert!(!rc_physics::is_free(&p.s.world(), &eye_box), "the eyes touch the pane");
    assert_eq!(parrot(4.5).health, 6.0, "unharmed in the pane");
    assert!(parrot(8.5).health < 6.0, "hurt in the stone");
    finish(p, dir);
}
