//! Family F10 end to end on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`, flat map): goat
//! (memories and horns saved), tadpole that becomes a frog, frog that swallows a small slime,
//! armadillo that rolls up on hit, axolotl in a bucket. Then rules on a fresh flat world (no test
//! world required).

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;
use rc_proto_v777::item::Inventory;

use super::super::super::mob::Mob;
use super::super::super::species::Kind;
use super::super::super::tests::{drain_until, kind_id, prep, run_ticks, saved};
use super::super::brain::{Act, Brain};
use super::super::goat;
use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::tests::{start_test, test_world};
use crate::tests_g3f13::{finish, open};

fn brainy_prep(world: &std::path::Path, tag: &str, mode: i32, items: &[(&str, i32)]) -> std::path::PathBuf {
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
    super::super::super::tests::settle(s, pos, 50);
}

/// Commands are handled in order with the other packets: no pause needed after one.
fn cmd(s: &rc_client::Session, c: &str) {
    s.link.send_command(c).unwrap();
}

fn added(s: &rc_client::Session, data: &rc_data::VersionData, kind: &str, secs: u64) -> Option<i32> {
    let k = kind_id(data, kind);
    let mut id = None;
    drain_until(s, secs, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e
            && a.kind == k
        {
            id = Some(a.id);
            return true;
        }
        false
    });
    id
}

/// 8 × 4 × 7 pool east of the player.
fn pool(s: &rc_client::Session, p: [f64; 3]) -> [f64; 3] {
    let (x, y, z) = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
    cmd(s, &format!("fill {} {} {} {} {} {} minecraft:water", x + 2, y - 4, z - 3, x + 9, y - 1, z + 3));
    [f64::from(x) + 5.5, f64::from(y) - 2.5, f64::from(z) + 0.5]
}

/// Summoned goat: finalization (jump and ram memories, horns), save.
#[test]
fn goat_finalized_and_saved() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10goat", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, &format!("summon minecraft:goat {} {} {}", p.pos[0] + 3.0, p.pos[1], p.pos[2]));
    let goat = added(&s, &data, "minecraft:goat", 10);
    assert!(goat.is_some(), "goat did not appear");
    run_ticks(&s, 30, |_| {});
    s.link.disconnect();
    handle.wait();
    let (cx, cz) = ((p.pos[0] + 3.0).floor() as i32 >> 4, p.pos[2].floor() as i32 >> 4);
    let ents = saved(&dir, cx, cz);
    let g = ents.iter().find(|e| e.get("id").and_then(Nbt::as_str) == Some("minecraft:goat")).expect("goat saved");
    for k in ["IsScreamingGoat", "HasLeftHorn", "HasRightHorn", "AgeLocked"] {
        assert!(g.get(k).is_some(), "field {k} missing");
    }
    let mem = g.get("Brain").and_then(|b| b.get("memories")).expect("memories");
    let lj = mem.get("minecraft:long_jump_cooling_down").and_then(|v| v.get("value")).and_then(Nbt::as_i64);
    let ram = mem.get("minecraft:ram_cooldown_ticks").and_then(|v| v.get("value")).and_then(Nbt::as_i64);
    eprintln!("goat: jump {lj:?}, ram {ram:?}");
    assert!(lj.is_some_and(|v| (0..=1200).contains(&v)), "jump cooldown");
    assert!(ram.is_some_and(|v| (0..=6000).contains(&v)), "ram cooldown");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Almost adult tadpole: becomes a frog (biome variant, persistent).
#[test]
fn tadpole_grows_into_frog() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10tadpole", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let c = pool(&s, p.pos);
    cmd(&s, &format!("summon minecraft:tadpole {} {} {} {{Age:23970}}", c[0], c[1], c[2]));
    let tadpole = added(&s, &data, "minecraft:tadpole", 10).expect("tadpole");
    let frog_k = kind_id(&data, "minecraft:frog");
    let (mut frog, mut gone) = (None, false);
    drain_until(&s, 10, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == frog_k => frog = Some(a.id),
            Event::Entity(EntityEvent::Remove(l)) if l.contains(&tadpole) => gone = true,
            _ => {}
        }
        frog.is_some() && gone
    });
    eprintln!("tadpole → frog: {frog:?}, tadpole removed {gone}");
    assert!(frog.is_some() && gone, "no conversion");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Frog and small slime: tongue (pose 9), slime swallowed (removed).
#[test]
fn frog_eats_small_slime() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10frog", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, &format!("summon minecraft:frog {} {} {}", p.pos[0] + 3.0, p.pos[1], p.pos[2]));
    let frog = added(&s, &data, "minecraft:frog", 10).expect("frog");
    cmd(&s, &format!("summon minecraft:slime {} {} {} {{Size:0,NoAI:1b}}", p.pos[0] + 5.0, p.pos[1], p.pos[2]));
    let slime = added(&s, &data, "minecraft:slime", 10).expect("slime");
    let (mut tongue, mut eaten) = (false, false);
    drain_until(&s, 40, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id, values }) if *id == frog => {
                tongue |= values.iter().any(|(i, v)| *i == 6 && *v == Meta::Pose(9));
            }
            Event::Entity(EntityEvent::Remove(l)) if l.contains(&slime) => eaten = true,
            _ => {}
        }
        tongue && eaten
    });
    eprintln!("frog: tongue {tongue}, slime swallowed {eaten}");
    assert!(tongue && eaten, "the frog does not swallow the slime");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Armadillo hit by the player: rolling up (state 1) then scared (state 2).
#[test]
fn armadillo_rolls_up_when_hit() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10armadillo", 0, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, &format!("summon minecraft:armadillo {} {} {}", p.pos[0] + 1.5, p.pos[1], p.pos[2]));
    let a = added(&s, &data, "minecraft:armadillo", 10).expect("armadillo");
    run_ticks(&s, 20, |_| {});
    s.link.send_attack(a).unwrap();
    let (mut rolling, mut scared) = (false, false);
    drain_until(&s, 6, |e| {
        if let Event::Entity(EntityEvent::Data { id, values }) = e
            && *id == a
        {
            for (i, v) in values {
                match (*i, v) {
                    (18, Meta::Variant(1, 36)) => rolling = true,
                    (18, Meta::Variant(2, 36)) => scared = true,
                    _ => {}
                }
            }
        }
        rolling && scared
    });
    eprintln!("armadillo: rolled up {rolling}, scared {scared}");
    assert!(rolling && scared, "the armadillo does not roll up");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first hotbar slot received an axolotl bucket.
fn axolotl_bucket_in_hand(data: &rc_data::VersionData, e: &Event) -> bool {
    let Event::Inventory(Inventory::Slot { slot: 36, stack: Some(st), .. }) = e else { return false };
    let items = data.registry("minecraft:item").expect("items");
    items.entries.iter().position(|n| n == "minecraft:axolotl_bucket") == Some(st.item as usize)
}

/// Axolotl in a water bucket: removed, axolotl bucket in hand.
#[test]
fn axolotl_bucket() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10axolotl", 0, &[("water_bucket", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let c = pool(&s, p.pos);
    cmd(&s, &format!("summon minecraft:axolotl {} {} {} {{NoAI:1b,Variant:2}}", c[0] - 3.0, c[1] + 1.5, c[2]));
    let a = added(&s, &data, "minecraft:axolotl", 10).expect("axolotl");
    s.link.send_carried_item(0).unwrap();
    run_ticks(&s, 6, |_| {});
    let (mut gone, mut in_hand) = (false, false);
    for _ in 0..20 {
        s.link.send_interact(a, 0, [0.0, 0.1, 0.0], false).unwrap();
        drain_until(&s, 1, |e| {
            gone |= matches!(e, Event::Entity(EntityEvent::Remove(l)) if l.contains(&a));
            in_hand |= axolotl_bucket_in_hand(&data, e);
            gone && in_hand
        });
        if gone {
            break;
        }
    }
    eprintln!("axolotl in bucket: removed {gone}, bucket in hand {in_hand}");
    assert!(gone, "axolotl not picked up");
    assert!(in_hand, "no axolotl bucket in hand");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// F10 demo world (screenshots): pool (axolotl, tadpole), goat on the grass, frog, armadillo,
/// sniffer, allay; AI off except `RUSTCRAFT_F10_AI`.
#[test]
#[ignore]
fn prep_f10_world() {
    let Some(out) = std::env::var_os("RUSTCRAFT_F10_PREP").map(std::path::PathBuf::from) else { return };
    // An existing world is never replaced: deleted first, it would be lost if the move below fails
    // (another volume).
    assert!(!out.exists(), "RUSTCRAFT_F10_PREP: {} already exists, name a new folder", out.display());
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10prep", 1, &[("water_bucket", 1), ("slime_ball", 16), ("amethyst_shard", 4)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    cmd(&s, &format!("fill {} {} {} {} {} {} minecraft:water", x + 9, y - 3, z - 4, x + 13, y - 1, z + 4));
    let ai = if std::env::var_os("RUSTCRAFT_F10_AI").is_some() { 0 } else { 1 };
    let w = |dx: f64, dy: f64, dz: f64| (f64::from(x) + dx, f64::from(y) + dy, f64::from(z) + dz);
    let mobs = [
        ("goat", w(4.5, 0.0, -4.5), ",HasLeftHorn:0b"),
        ("frog", w(4.5, 0.0, -1.5), ",variant:\"minecraft:warm\""),
        ("armadillo", w(4.5, 0.0, 1.0), ",state:\"scared\""),
        ("sniffer", w(6.5, 0.0, 4.5), ""),
        ("allay", w(3.0, 1.2, 3.0), ",equipment:{mainhand:{id:\"minecraft:diamond\",count:1}}"),
        ("axolotl", w(11.0, -1.5, -2.0), ",Variant:4"),
        ("tadpole", w(11.0, -1.5, 2.0), ""),
    ];
    for (k, (mx, my, mz), extra) in mobs {
        cmd(
            &s,
            &format!(
                "summon minecraft:{k} {mx} {my} {mz} {{NoAI:{ai}b,PersistenceRequired:1b,Rotation:[90f,0f]{extra}}}"
            ),
        );
    }
    cmd(&s, &format!("tp @s {} {} {} -90 30", f64::from(x) - 3.5, f64::from(y), f64::from(z) + 0.5));
    // Every command above handled, then the scene settled, whatever the load of the machine.
    run_ticks(&s, 30, |_| {});
    s.link.disconnect();
    handle.wait();
    std::fs::rename(&dir, &out).unwrap();
    eprintln!("world prepared: {}", out.display());
}

/// Diagnostic: messages of a mob summoned for 20 s (`RUSTCRAFT_F10_DIAG` = species).
#[test]
#[ignore]
fn diag_f10_messages() {
    let Ok(kind) = std::env::var("RUSTCRAFT_F10_DIAG") else { return };
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = brainy_prep(&world, "f10diag", 1, &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, &format!("summon minecraft:{kind} {} {} {}", p.pos[0] + 5.0, p.pos[1], p.pos[2]));
    let id = added(&s, &data, &format!("minecraft:{kind}"), 10).expect("mob");
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Data { id: i, values }) if *i == id => eprintln!("data {values:?}"),
            Event::Entity(EntityEvent::Remove(l)) if l.contains(&id) => eprintln!("removed"),
            Event::Entity(EntityEvent::Event { id: i, event }) if *i == id => eprintln!("event {event}"),
            Event::Entity(EntityEvent::Teleport(t)) if t.id == id => eprintln!("teleport {:?}", t),
            _ => {}
        }
        false
    });
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Fresh flat world ----------

fn run(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

fn game_tick(p: &mut Probe) {
    p.s.game_tick();
    p.s.tick += 1;
}

/// Identifiers of the mobs of `kind`, in the order of the list.
fn ids(p: &Probe, kind: Kind) -> Vec<i32> {
    p.s.mobs.of_kind(kind).map(|m| m.id).collect()
}

/// Mob `id` taken out of the list with its brain apart, as during its AI step.
fn take_with_brain(p: &mut Probe, id: i32) -> (usize, Box<Mob>, Box<Brain>) {
    let slot = p.s.mob_index(id).expect("mob");
    let mut m = p.s.mobs.list.take(slot).expect("mob");
    let b = m.bm.brain.take().expect("brain");
    (slot, m, b)
}

fn put_back(p: &mut Probe, (slot, mut m, b): (usize, Box<Mob>, Box<Brain>)) {
    m.bm.brain = Some(b);
    p.s.mobs.list.put(slot, m);
}

/// Two frogs in love: the one that ends the breeding carries the spawn and turns to laying it.
/// Before: the memory was written to the brain the frog does not hold during its own AI step, so no
/// frog bred by the player ever laid.
#[test]
fn bred_frog_is_pregnant_and_turns_to_laying() {
    let (mut p, dir) = open("frogbreed");
    run(&mut p, "summon minecraft:frog 20.5 -60 0.5 {PersistenceRequired:1b}");
    run(&mut p, "summon minecraft:frog 21.5 -60 0.5 {PersistenceRequired:1b}");
    for m in p.s.mobs.list.iter_mut().filter(|m| m.kind == Kind::Frog) {
        m.in_love = 600;
    }
    // They breed 60 to 109 ticks after they see each other, well within the 600 ticks of love.
    let bred = |p: &Probe| p.s.mobs.of_kind(Kind::Frog).all(|m| m.age > 0);
    for _ in 0..600 {
        if bred(&p) {
            break;
        }
        game_tick(&mut p);
    }
    assert!(bred(&p), "the frogs did not breed");
    let brains: Vec<&Brain> = p.s.mobs.of_kind(Kind::Frog).map(|m| m.bm.brain.as_deref().expect("brain")).collect();
    let pregnant: Vec<&&Brain> = brains.iter().filter(|b| b.mem.pregnant.has()).collect();
    assert_eq!((brains.len(), pregnant.len()), (2, 1), "one of the two frogs carries the spawn");
    assert_eq!(pregnant[0].act, Act::LaySpawn, "activity of the pregnant frog");
    finish(p, dir);
}

/// Without gravity every trajectory has zero speed: the goat still prepares its jump, but the
/// launch vector (0 / 0) is not a number and is ignored like by the game, the goat keeps its motion.
/// Before: its velocity, then its position, became NaN.
#[test]
fn long_jump_without_gravity_keeps_a_finite_velocity() {
    const MOTION: [f64; 3] = [0.0, -0.0784, 0.0];
    let (mut p, dir) = open("goatweightless");
    // Three blocks high: the goat cannot walk to the top.
    run(&mut p, "fill 133 -60 0 133 -58 0 minecraft:stone");
    run(&mut p, "summon minecraft:goat 130.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    let goat_id = ids(&p, Kind::Goat)[0];
    let (slot, mut m, mut b) = take_with_brain(&mut p, goat_id);
    m.attrs.gravity.base = 0.0;
    m.on_ground = true;
    m.vel = MOTION;
    let mut jump = goat::long_jump(600, 1200, 5, 5, false);
    jump.candidates = vec![([133, -57, 0], 1)];
    goat::long_jump_tick(&mut p.s, &mut m, &mut b, &mut jump, 0);
    assert_eq!(jump.chosen, Some([0.0; 3]), "zero-speed trajectory kept, as in the game");
    goat::long_jump_tick(&mut p.s, &mut m, &mut b, &mut jump, 40);
    assert!(b.mem.lj_mid.has(), "jump not launched");
    assert_eq!(m.vel, MOTION);
    put_back(&mut p, (slot, m, b));
    finish(p, dir);
}

/// A ram passes through the other goats and hits the first other mob it touches.
#[test]
fn ram_ignores_goats_and_hits_the_next_mob() {
    let (mut p, dir) = open("goatram");
    for (kind, x) in [("goat", 130.5), ("goat", 130.6), ("cow", 130.7)] {
        run(&mut p, &format!("summon minecraft:{kind} {x} -60 0.5 {{NoAI:1b,PersistenceRequired:1b}}"));
    }
    let (goats, cow) = (ids(&p, Kind::Goat), ids(&p, Kind::Cow)[0]);
    let health = |p: &Probe, id: i32| p.s.mob_ref(id).expect("mob").health;
    let (goat_before, cow_before) = (health(&p, goats[1]), health(&p, cow));
    let (slot, mut m, mut b) = take_with_brain(&mut p, goats[0]);
    b.mem.ram_target.set([135.5, -60.0, 0.5]);
    goat::ram_tick(&mut p.s, &mut m, &mut b, [-1.0, 0.0, 0.0]);
    assert!(!b.mem.ram_target.has() && b.mem.ram_cd.has(), "ram not ended by the hit");
    put_back(&mut p, (slot, m, b));
    assert!(health(&p, cow) < cow_before, "cow not hit");
    assert_eq!(health(&p, goats[1]), goat_before, "goat hit by a goat");
    finish(p, dir);
}

/// A gold axolotl taken in a water bucket: the bucket in hand holds its variant, the axolotl leaves
/// the world.
#[test]
fn gold_axolotl_taken_into_the_held_bucket() {
    let (mut p, dir) = open("axolotlbucket");
    run(&mut p, "summon minecraft:axolotl 2.5 -60 0.5 {NoAI:1b,Variant:2,PersistenceRequired:1b}");
    p.s.held = 0;
    p.s.slots[36] = Some(Stack { id: "minecraft:water_bucket".into(), count: 1, components: None });
    game_tick(&mut p);
    p.take_events();
    let axolotl = ids(&p, Kind::Axolotl)[0];
    assert!(p.s.player_interact(axolotl, 0), "axolotl not taken");
    game_tick(&mut p);
    let events = p.take_events();
    assert!(events.iter().any(|e| axolotl_bucket_in_hand(&p.s.data, e)), "no axolotl bucket sent: {events:?}");
    let bucket = p.s.slots[36].as_ref().expect("held bucket");
    let variant = crate::items::component(bucket, "minecraft:axolotl/variant").and_then(Nbt::as_str);
    assert_eq!((bucket.id.as_str(), variant), ("minecraft:axolotl_bucket", Some("gold")));
    assert!(p.s.mob_ref(axolotl).is_none_or(|m| m.removed), "axolotl still in the world");
    finish(p, dir);
}
