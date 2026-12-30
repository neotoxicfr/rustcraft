//! Mobs end to end on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`, flat map):
//! spawn eggs, wandering, player hits and loot, zombie that hits, creeper that
//! explodes, skeleton that shoots, save. Absent: tests ignored.

use std::time::{Duration, Instant};

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;

use crate::tests::{fresh_copy, start_test, test_world};

/// Copy of the world: game mode, difficulty, inventory (hotbar: `items`), full health.
pub(super) fn prep(
    world: &std::path::Path,
    tag: &str,
    game_type: i32,
    difficulty: &str,
    items: &[(&str, i32)],
) -> std::path::PathBuf {
    let dir = fresh_copy(world, tag);
    prep_in(&dir, game_type, difficulty, items);
    dir
}

/// `prep` on the world folder `dir` itself.
pub(super) fn prep_in(dir: &std::path::Path, game_type: i32, difficulty: &str, items: &[(&str, i32)]) {
    let lp = dir.join("level.dat");
    let mut root = crate::nbtio::read_dat(&lp).unwrap();
    if let Some(d) = crate::nbtio::get_mut(&mut root, "Data") {
        let mut ds = d.get("difficulty_settings").cloned().unwrap_or(Nbt::Compound(Vec::new()));
        crate::nbtio::set(&mut ds, "difficulty", Nbt::String(difficulty.into()));
        crate::nbtio::set(d, "difficulty_settings", ds);
    }
    std::fs::write(&lp, crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).unwrap();
    // Mob loot (disabled on the test map).
    let gp = dir.join("data").join("minecraft").join("game_rules.dat");
    let mut g = crate::nbtio::read_dat(&gp).unwrap_or(Nbt::Compound(Vec::new()));
    let mut d = g.get("data").cloned().unwrap_or(Nbt::Compound(Vec::new()));
    crate::nbtio::set(&mut d, "minecraft:mob_drops", Nbt::Byte(1));
    crate::nbtio::set(&mut g, "data", d);
    std::fs::write(&gp, crate::nbtio::gzip(&crate::nbtio::encode_root(&g))).unwrap();
    let inv: Vec<Nbt> = items
        .iter()
        .enumerate()
        .map(|(i, (id, n))| {
            Nbt::Compound(vec![
                ("Slot".into(), Nbt::Byte(i as i8)),
                ("id".into(), Nbt::String(format!("minecraft:{id}"))),
                ("count".into(), Nbt::Int(*n)),
            ])
        })
        .collect();
    for e in std::fs::read_dir(dir.join("players").join("data")).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("dat") {
            continue;
        }
        let mut pl = crate::nbtio::read_dat(&p).unwrap();
        crate::nbtio::set(&mut pl, "playerGameType", Nbt::Int(game_type));
        crate::nbtio::set(&mut pl, "Inventory", Nbt::List(inv.clone()));
        crate::nbtio::set(&mut pl, "Health", Nbt::Float(20.0));
        crate::nbtio::set(&mut pl, "foodLevel", Nbt::Int(20));
        crate::nbtio::set(&mut pl, "SelectedItemSlot", Nbt::Int(0));
        crate::nbtio::remove(&mut pl, "equipment");
        let mut ab = pl.get("abilities").cloned().unwrap_or(Nbt::Compound(Vec::new()));
        for k in ["flying", "invulnerable"] {
            crate::nbtio::set(&mut ab, k, Nbt::Byte(0));
        }
        crate::nbtio::set(&mut ab, "instabuild", Nbt::Byte(i8::from(game_type == 1)));
        crate::nbtio::set(&mut ab, "mayfly", Nbt::Byte(i8::from(game_type == 1)));
        crate::nbtio::set(&mut pl, "abilities", ab);
        std::fs::write(&p, crate::nbtio::gzip(&crate::nbtio::encode_root(&pl))).unwrap();
    }
}

/// The folder next to `dir` whose name is `dir`'s followed by `suffix`.
fn sibling(dir: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = dir.file_name().expect("world folder name").to_os_string();
    name.push(suffix);
    dir.with_file_name(name)
}

/// Puts the world prepared in `staged` (next to `dir`, so on the same volume) in place of the
/// world folder `dir`. The original is moved aside (`<dir>.src`) and deleted only once the new
/// world holds its name; a failed move puts it back. A folder already at the aside name is never
/// touched: refused.
pub(super) fn replace_world(dir: &std::path::Path, staged: &std::path::Path) -> std::io::Result<()> {
    let aside = sibling(dir, ".src");
    if aside.exists() {
        let text = format!("{} already exists: move it away first", aside.display());
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, text));
    }
    std::fs::rename(dir, &aside)?;
    if let Err(e) = std::fs::rename(staged, dir) {
        std::fs::rename(&aside, dir)?;
        return Err(e);
    }
    std::fs::remove_dir_all(&aside)
}

/// Copy of the world folder `dir` made next to it (`<dir>.prep`), to prepare and hand to
/// `replace_world`; erased at the end of the test if anything fails before. A folder already at
/// that name is never touched: refused.
pub(super) fn staged_copy(dir: &std::path::Path) -> std::path::PathBuf {
    let staged = sibling(dir, ".prep");
    assert!(!staged.exists(), "{} already exists: move it away first", staged.display());
    let staged = rc_testdata::scratch(staged);
    crate::tests::copy_dir(dir, &staged);
    staged
}

/// Preparation of a demonstration world (`RUSTCRAFT_S4_PREP=<world folder>`,
/// `RUSTCRAFT_S4_SCENARIO=eggs|fight`): eggs in the hotbar, mode and difficulty. The world is
/// prepared in a copy next to it (`<dir>.prep`, erased if anything fails), then takes its place.
#[test]
#[ignore]
fn prep_mobs_world() {
    let (Ok(dir), Ok(sc)) = (std::env::var("RUSTCRAFT_S4_PREP"), std::env::var("RUSTCRAFT_S4_SCENARIO")) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let staged = staged_copy(&dir);
    let (mode, items): (i32, Vec<(&str, i32)>) = match sc.as_str() {
        "mine" => (0, vec![("iron_pickaxe", 1), ("stone", 16)]),
        // F03: cubes placed in front of the player (screenshots).
        s if s.starts_with("cubes") => (
            if s == "cubes" { 1 } else { 0 },
            vec![("slime_spawn_egg", 8), ("magma_cube_spawn_egg", 8), ("sulfur_cube_spawn_egg", 8), ("tnt", 4)],
        ),
        "fight" => (
            0,
            vec![
                ("diamond_sword", 1),
                ("zombie_spawn_egg", 4),
                ("skeleton_spawn_egg", 4),
                ("creeper_spawn_egg", 4),
                ("spider_spawn_egg", 4),
                ("cow_spawn_egg", 4),
            ],
        ),
        _ => (
            1,
            vec![
                ("cow_spawn_egg", 8),
                ("pig_spawn_egg", 8),
                ("sheep_spawn_egg", 8),
                ("chicken_spawn_egg", 8),
                ("wolf_spawn_egg", 8),
                ("cat_spawn_egg", 8),
                ("villager_spawn_egg", 8),
                ("zombie_spawn_egg", 8),
                ("skeleton_spawn_egg", 8),
            ],
        ),
    };
    prep_in(&staged, mode, "normal", &items);
    if sc.starts_with("cubes") {
        cubes_scene(&staged, &sc);
    }
    replace_world(&dir, &staged).unwrap();
    eprintln!("world prepared: {}", dir.display());
}

/// The demonstration world takes the place of the original without ever losing it: a folder
/// already at the aside name is refused and left as it was, a failed move puts the original
/// back, a successful one leaves only the new world. Fails on the code before (the aside folder
/// was deleted first, the original deleted before the move).
#[test]
fn replacing_a_world_never_loses_the_original() {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-sim-replace-world-{}", std::process::id())));
    let write = |d: &std::path::Path, text: &str| {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("level.dat"), text).unwrap();
    };
    let read = |d: &std::path::Path| std::fs::read_to_string(d.join("level.dat")).ok();
    let dir = root.join("Demo");
    let (aside, staged) = (sibling(&dir, ".src"), sibling(&dir, ".prep"));
    write(&dir, "original");
    write(&staged, "demo");
    write(&aside, "another folder");
    assert!(replace_world(&dir, &staged).is_err(), "replaced over an existing aside folder");
    assert_eq!(read(&aside).as_deref(), Some("another folder"), "existing aside folder touched");
    assert_eq!(read(&dir).as_deref(), Some("original"), "original lost on a refusal");
    std::fs::remove_dir_all(&aside).unwrap();
    assert!(replace_world(&dir, &root.join("missing")).is_err(), "nothing to move, yet replaced");
    assert_eq!(read(&dir).as_deref(), Some("original"), "original lost on a failed move");
    replace_world(&dir, &staged).unwrap();
    assert_eq!(read(&dir).as_deref(), Some("demo"), "demonstration world not in place");
    assert!(!aside.exists() && !staged.exists(), "folders left beside the world");
}

/// Player moved (files of all the players).
pub(super) fn move_player(dir: &std::path::Path, pos: [f64; 3]) {
    for e in std::fs::read_dir(dir.join("players").join("data")).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("dat") {
            continue;
        }
        let mut pl = crate::nbtio::read_dat(&p).unwrap();
        crate::nbtio::set(&mut pl, "Pos", Nbt::List(pos.iter().map(|&v| Nbt::Double(v)).collect()));
        std::fs::write(&p, crate::nbtio::gzip(&crate::nbtio::encode_root(&pl))).unwrap();
    }
}

pub(super) fn kind_id(data: &rc_data::VersionData, name: &str) -> i32 {
    data.registry("minecraft:entity_type").unwrap().entries.iter().position(|e| e == name).unwrap() as i32
}

/// Places an egg (hotbar slot 0, main hand) on the ground `dx` blocks east of the player;
/// returns the identifier of the announced mob.
pub(super) fn spawn_egg(
    s: &rc_client::Session,
    data: &rc_data::VersionData,
    p: [f64; 3],
    dx: i32,
    slot: i16,
    kind: &str,
    seq: i32,
) -> i32 {
    s.link.send_carried_item(slot).unwrap();
    let ground = [p[0].floor() as i32 + dx, p[1].floor() as i32 - 1, p[2].floor() as i32];
    s.link.send_use_item_on(ground, 1, [0.5, 1.0, 0.5], false, seq).unwrap();
    let k = kind_id(data, kind);
    let mut id = None;
    // Game time: under load, 10 s of wall clock covered too few ticks.
    drain_until(s, 10, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e
            && a.kind == k
        {
            id = Some(a.id);
        }
        id.is_some()
    });
    id.unwrap_or_else(|| panic!("{kind} did not appear"))
}

/// Anti-hang guard of the load-proof waits below, never their normal path: reaching it means the
/// world stopped answering or its time stopped advancing.
pub(super) const HANG_GUARD: Duration = Duration::from_secs(300);

/// Waits for an event satisfying `f` for `secs` seconds of GAME time (counted on the time syncs the
/// world sends every 20 ticks). `crate::tests::wait_game` also stops at `5 × secs + 10` s of wall
/// clock, which cut waits short when the world ran at a few ticks per second (whole suite on two
/// cores): it is called again for the game time left, the wall clock being only an anti-hang
/// guard. Link closed: false.
pub(super) fn drain_until(s: &rc_client::Session, secs: u64, mut f: impl FnMut(&Event) -> bool) -> bool {
    let start = Instant::now();
    let guard = HANG_GUARD + Duration::from_secs(secs * 5);
    let (first, last) = (std::cell::Cell::new(None::<i64>), std::cell::Cell::new(0i64));
    let mut see = |e: &Event| {
        if let Event::Time { game_time, .. } = e {
            first.set(first.get().or(Some(*game_time)));
            last.set(*game_time);
        }
        f(e)
    };
    loop {
        let left = secs as i64 * 20 - first.get().map_or(0, |f0| last.get() - f0);
        if left <= 0 {
            return false;
        }
        if crate::tests::wait_game(s, (left as u64).div_ceil(20), &mut see) {
            return true;
        }
        if secs as i64 * 20 - first.get().map_or(0, |f0| last.get() - f0) <= 0 {
            return false;
        }
        // Stopped by its wall clock (or a closed link) before the game time: one event (still in
        // the window) tells which.
        match s.events.try_recv() {
            Err(crossbeam_channel::TryRecvError::Disconnected) => return false,
            Ok(e) if see(&e) => return true,
            _ => {}
        }
        assert!(start.elapsed() < guard, "anti-hang guard: {secs} s of game time not elapsed within {guard:?}");
    }
}

/// Chunks within `r` of the chunk holding `pos`.
pub(super) fn chunks_around(pos: [f64; 3], r: i32) -> Vec<(i32, i32)> {
    let (cx, cz) = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
    (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (cx + dx, cz + dz))).collect()
}

/// Waits until every chunk of `want` has been sent: the world reads them on a separate thread,
/// slower under load, and refuses `fill` in a chunk not loaded yet ("argument.pos.unloaded").
/// The events before are dropped: to call right after `start_test` (chunks follow the teleport).
pub(super) fn wait_chunks(s: &rc_client::Session, want: &[(i32, i32)]) {
    wait_chunks_or(s, want, |_| false);
}

/// `wait_chunks`, every event received meanwhile given to `f`; true as soon as `f` returns true.
/// Game-time windows of a scenario with injected mobs start after it: counted from the join, they
/// included the reading of the mobs' chunks, which takes more ticks under load.
pub(super) fn wait_chunks_or(s: &rc_client::Session, want: &[(i32, i32)], mut f: impl FnMut(&Event) -> bool) -> bool {
    let mut missing = want.to_vec();
    let start = Instant::now();
    while !missing.is_empty() {
        let Ok(e) = s.events.recv_timeout(HANG_GUARD.saturating_sub(start.elapsed())) else {
            panic!("anti-hang guard: chunks {missing:?} not sent within {HANG_GUARD:?}");
        };
        if f(&e) {
            return true;
        }
        if let Event::Chunk(c) = &e {
            missing.retain(|&m| m != (c.x, c.z));
        }
    }
    false
}

/// Waits for an event satisfying `f`, without a time budget (anti-hang guard only): for what
/// follows background work, such as the announcement of a mob injected in a chunk that is read on
/// a separate thread. False if the link closes or the guard is reached.
pub(super) fn wait_until(s: &rc_client::Session, mut f: impl FnMut(&Event) -> bool) -> bool {
    let start = Instant::now();
    loop {
        match s.events.recv_timeout(HANG_GUARD.saturating_sub(start.elapsed())) {
            Ok(e) if f(&e) => return true,
            Ok(_) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return false,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                eprintln!("anti-hang guard: awaited event not seen within {HANG_GUARD:?}");
                return false;
            }
        }
    }
}

/// Load-proof barrier: game time at which the world handled every packet sent before (it handles
/// them in order at the start of a tick and answers `time query gametime` in that tick). The
/// events received before the answer go to `seen`. Needs commands allowed.
pub(super) fn server_time(s: &rc_client::Session, mut seen: impl FnMut(&Event)) -> i64 {
    s.link.send_command("time query gametime").unwrap();
    let start = Instant::now();
    loop {
        let Ok(e) = s.events.recv_timeout(HANG_GUARD.saturating_sub(start.elapsed())) else {
            panic!("anti-hang guard: no answer to `time query gametime` within {HANG_GUARD:?} (commands allowed?)");
        };
        if let Some(t) = game_time_answer(&e) {
            return t;
        }
        seen(&e);
    }
}

fn game_time_answer(e: &Event) -> Option<i64> {
    let Event::Chat { component, .. } = e else { return None };
    let rc_text::Content::Translate { key, with, .. } = &component.content else { return None };
    if key != "commands.time.query.gametime" {
        return None;
    }
    match with.first()? {
        rc_text::Arg::Text(t) => t.parse().ok(),
        rc_text::Arg::Component(c) => match &c.content {
            rc_text::Content::Text(t) => t.parse().ok(),
            _ => None,
        },
    }
}

/// Lets the world run at least `ticks` ticks after every packet sent so far: the load-proof form
/// of a sleep (under load, a sleep of a few hundred ms covers fewer ticks, down to none). The
/// events received meanwhile go to `seen`. Needs commands allowed. [`HANG_GUARD`] without the
/// game time advancing (a frozen world still answers each query): panic.
pub(super) fn run_ticks(s: &rc_client::Session, ticks: i64, mut seen: impl FnMut(&Event)) {
    let start = server_time(s, &mut seen);
    let (mut last, mut progress) = (start, Instant::now());
    while last < start + ticks {
        let now = server_time(s, &mut seen);
        if now > last {
            (last, progress) = (now, Instant::now());
        }
        assert!(progress.elapsed() < HANG_GUARD, "anti-hang guard: the game time stayed at {last} for {HANG_GUARD:?}");
    }
}

/// Chunks around the player sent, then `ticks` ticks of play: the load-proof form of the former
/// opening "sleep, then a command without effect" (chunks loaded and player ready before the
/// first command). Needs commands allowed.
pub(super) fn settle(s: &rc_client::Session, pos: [f64; 3], ticks: i64) {
    wait_chunks(s, &chunks_around(pos, 2));
    run_ticks(s, ticks, |_| {});
}

/// Commands allowed in the copy of the world (`server_time`, `run_ticks`).
pub(super) fn allow_commands(dir: &std::path::Path) {
    let lp = dir.join("level.dat");
    let mut root = crate::nbtio::read_dat(&lp).unwrap();
    if let Some(d) = crate::nbtio::get_mut(&mut root, "Data") {
        crate::nbtio::set(d, "allowCommands", Nbt::Byte(1));
    }
    std::fs::write(&lp, crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).unwrap();
}

/// Creative: cow from an egg, it wanders (relative moves received), then save and re-read.
#[test]
fn cow_egg_wander_and_save() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4cow", 1, "normal", &[("cow_spawn_egg", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    let id = spawn_egg(&s, &data, p.pos, 3, 0, "minecraft:cow", 2);
    let mut moves = 0;
    drain_until(&s, 25, |e| {
        if let Event::Entity(EntityEvent::Move(m)) = e
            && m.id == id
            && m.delta.is_some()
        {
            moves += 1;
        }
        moves >= 5
    });
    eprintln!("cow {id}: {moves} moves");
    assert!(moves >= 5, "the cow does not wander ({moves})");
    s.link.disconnect();
    handle.wait();
    // Re-read: the cow is announced again.
    let (s, handle, _) = start_test(&dir, data.clone());
    let k = kind_id(&data, "minecraft:cow");
    // Without a time budget: the cow's chunk is read on a separate thread, slower under load.
    let back = wait_until(&s, |e| matches!(e, Event::Entity(EntityEvent::Add(a)) if a.kind == k));
    assert!(back, "cow not read back");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: the hit cow dies (event 3) and drops its loot and experience. An adult cow killed by
/// the player always drops both (1 to 3 beef, 1 to 3 experience), by two separate paths: each is
/// required.
#[test]
fn player_kills_cow_loot() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4kill", 0, "normal", &[("cow_spawn_egg", 1), ("diamond_sword", 1)]);
    allow_commands(&dir);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    let id = spawn_egg(&s, &data, p.pos, 2, 0, "minecraft:cow", 2);
    s.link.send_carried_item(1).unwrap();
    // Sword charged (16 ticks), then 18 ticks between hits (charge and invulnerability over):
    // counted in ticks, a wall-clock pause covered fewer under load and the hits did not count.
    run_ticks(&s, 16, |_| {});
    let (item, orb) = (kind_id(&data, "minecraft:item"), kind_id(&data, "minecraft:experience_orb"));
    let (mut dead, mut hurts, mut items, mut orbs) = (false, 0, 0, 0);
    for _ in 0..8 {
        // Once it is dead, the rounds left only wait for what it drops.
        if !dead {
            s.link.send_attack(id).unwrap();
            s.link.send_punch().unwrap();
        }
        run_ticks(&s, 18, |e| match e {
            Event::Entity(EntityEvent::Damage(rc_proto_v777::entity::DamageEvent { id: i, .. })) if *i == id => hurts += 1,
            Event::Entity(EntityEvent::Event { id: i, event: 3 }) if *i == id => dead = true,
            Event::Entity(EntityEvent::Add(a)) if a.kind == item => items += 1,
            Event::Entity(EntityEvent::Add(a)) if a.kind == orb => orbs += 1,
            _ => {}
        });
        if dead && items > 0 && orbs > 0 {
            break;
        }
    }
    eprintln!("hits {hurts}, dead {dead}, items {items}, orbs {orbs}");
    assert!(dead, "cow not killed");
    assert!(items > 0, "no loot");
    assert!(orbs > 0, "no experience");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival, normal: the zombie placed 3 blocks away comes to hit the player (health goes down).
#[test]
fn zombie_hits_player() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4zombie", 0, "normal", &[("zombie_spawn_egg", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    let _ = spawn_egg(&s, &data, p.pos, 3, 0, "minecraft:zombie", 2);
    let hit = drain_until(&s, 15, |e| matches!(e, Event::Health { health, .. } if *health < 20.0));
    assert!(hit, "the zombie did not hit");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: the creeper placed 2 blocks away swells and explodes.
#[test]
fn creeper_explodes() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4creeper", 0, "normal", &[("creeper_spawn_egg", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    let _ = spawn_egg(&s, &data, p.pos, 2, 0, "minecraft:creeper", 2);
    let boom = drain_until(&s, 15, |e| matches!(e, Event::Explode(_)));
    assert!(boom, "no explosion");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: the skeleton placed 5 blocks away shoots arrows. The egg's block within reach: the
/// server refuses a block farther than the reach (4.5) plus 1 from the eyes, which a block 8 away
/// always was.
#[test]
fn skeleton_shoots() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4skel", 0, "normal", &[("skeleton_spawn_egg", 1)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    let skel = spawn_egg(&s, &data, p.pos, 5, 0, "minecraft:skeleton", 2);
    let arrow = kind_id(&data, "minecraft:arrow");
    let mut owner = None;
    let shot = drain_until(&s, 15, |e| match e {
        Event::Entity(EntityEvent::Add(a)) if a.kind == arrow => {
            owner = Some(a.data);
            true
        }
        _ => false,
    });
    assert!(shot, "no arrow");
    // Spawn data of a projectile: shooter identifier as is (no +1).
    assert_eq!(owner, Some(skel), "shooter announced");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Numeric comparisons with the official server ----------

/// Entities added to the entity chunks of the world (main dimension).
pub(super) fn inject(dir: &std::path::Path, ents: &[Nbt]) {
    use std::collections::BTreeMap;
    let mut by: BTreeMap<(i32, i32), Vec<Nbt>> = BTreeMap::new();
    for e in ents {
        let p = crate::nbtio::f64s::<3>(e.get("Pos")).unwrap();
        by.entry(((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)).or_default().push(e.clone());
    }
    let edir = dir.join("dimensions").join("minecraft").join("overworld").join("entities");
    for ((cx, cz), list) in by {
        let path = edir.join(crate::region::region_name(cx, cz));
        let mut r = crate::region::RegionFile::open_or_create(&path).unwrap();
        let root = Nbt::Compound(vec![
            ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
            ("Position".into(), Nbt::IntArray(vec![cx, cz])),
            ("Entities".into(), Nbt::List(list)),
        ]);
        r.write(crate::region::local_index(cx, cz), cx, cz, &crate::nbtio::encode_root(&root)).unwrap();
        r.close().unwrap();
    }
}

/// Entities saved from a chunk.
pub(super) fn saved(dir: &std::path::Path, cx: i32, cz: i32) -> Vec<Nbt> {
    let path = dir
        .join("dimensions")
        .join("minecraft")
        .join("overworld")
        .join("entities")
        .join(crate::region::region_name(cx, cz));
    let Ok(mut r) = crate::region::RegionFile::open(&path, false) else { return Vec::new() };
    let Ok(Some(b)) = r.read(crate::region::local_index(cx, cz), cx, cz) else { return Vec::new() };
    let root = crate::nbtio::parse_root(&b).unwrap();
    crate::nbtio::list(root.get("Entities")).to_vec()
}

pub(super) fn mob_nbt(id: &str, pos: [f64; 3], extra: Vec<(String, Nbt)>) -> Nbt {
    let mut f = vec![
        ("id".to_owned(), Nbt::String(format!("minecraft:{id}"))),
        ("Pos".to_owned(), Nbt::List(pos.iter().map(|&v| Nbt::Double(v)).collect())),
        ("PersistenceRequired".to_owned(), Nbt::Byte(1)),
    ];
    f.extend(extra);
    Nbt::Compound(f)
}

fn health_of(list: &[Nbt], id: &str) -> Vec<f32> {
    list.iter()
        .filter(|e| e.get("id").and_then(Nbt::as_str) == Some(id))
        .filter_map(|e| crate::nbtio::float(e, "Health"))
        .collect()
}

/// Fall of 10 blocks (cow, immune chicken, zombie) and explosion of a creeper lit 3 blocks
/// from a zombie without AI: healths read back after saving. Figures of the official server (same
/// scenario, `S4-notes.md`): cow 3, chicken 4, zombie 13; zombie blown away: see notes.
#[test]
fn parity_fall_and_blast() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4parity", 1, "normal", &[]);
    // Clear area of the flat map (same scenario as on the official server).
    let (x, z) = (210.5, 210.5);
    move_player(&dir, [x + 4.0, -59.0, z - 4.0]);
    let none = || Vec::new();
    inject(
        &dir,
        &[
            mob_nbt("cow", [x, -49.0, z], none()),
            mob_nbt("chicken", [x + 2.0, -49.0, z], none()),
            mob_nbt("pig", [x + 8.0, -59.0, z], vec![("NoAI".into(), Nbt::Byte(1))]),
            mob_nbt("creeper", [x + 8.0, -59.0, z + 5.0], vec![("ignited".into(), Nbt::Byte(1))]),
        ],
    );
    allow_commands(&dir);
    let data = std::sync::Arc::new(data);
    let (s, handle, _) = start_test(&dir, data.clone());
    // Their chunks loaded, then 80 ticks (fall, fuse of 30 ticks): under load, 4 s of wall clock
    // ended before the creeper went off.
    wait_chunks(&s, &chunks_around([x, -59.0, z], 1));
    run_ticks(&s, 80, |_| {});
    s.link.disconnect();
    handle.wait();
    let all: Vec<Nbt> =
        (12..=14).flat_map(|cx| (12..=14).map(move |cz| (cx, cz))).flat_map(|(cx, cz)| saved(&dir, cx, cz)).collect();
    eprintln!(
        "cow {:?}, chicken {:?}, pig {:?}",
        health_of(&all, "minecraft:cow"),
        health_of(&all, "minecraft:chicken"),
        health_of(&all, "minecraft:pig")
    );
    assert_eq!(health_of(&all, "minecraft:cow"), vec![3.0]);
    assert_eq!(health_of(&all, "minecraft:chicken"), vec![4.0]);
    // Official server: 4.9166665 (seen part 1, damage 5.0833335).
    assert_eq!(health_of(&all, "minecraft:pig"), vec![4.916_666_5]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival: breaking grass with a pickaxe → the held slot is sent back with the wear component,
/// and the item on the ground is announced with its stack (metadata 8).
#[test]
fn pickaxe_wear_and_drop_sent() {
    use rc_proto_v777::item::Inventory;
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4wear", 0, "normal", &[("iron_pickaxe", 1)]);
    allow_commands(&dir);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    s.link.send_carried_item(0).unwrap();
    // Player on the ground (otherwise mining speed / 5) and chunks loaded before the hit.
    s.link.send_move(rc_client::link::Move::Pos { pos: p.pos }, true, false).unwrap();
    wait_chunks(&s, &chunks_around(p.pos, 1));
    run_ticks(&s, 20, |_| {});
    let ground = [p.pos[0].floor() as i32 + 1, p.pos[1].floor() as i32 - 1, p.pos[2].floor() as i32];
    s.link.send_player_action(0, ground, 1, 3).unwrap();
    // Grass with a pickaxe: 18 ticks. End sent after 70 % (otherwise deferred break, which the game never
    // does for a recently connected player: see `delayed_destroy_uses_the_start_tick`). Counted in
    // ticks: under load, 1.5 s of wall clock covered fewer than the 13 needed.
    run_ticks(&s, 30, |_| {});
    s.link.send_player_action(3, ground, 1, 4).unwrap();
    let item = kind_id(&data, "minecraft:item");
    let components = &data.registry("minecraft:data_component_type").unwrap().entries;
    let damage = components.iter().position(|e| e == "minecraft:damage").unwrap() as u16;
    let (mut wear, mut item_meta, mut item_add) = (None, false, None);
    drain_until(&s, 4, |e| {
        match e {
            Event::Inventory(Inventory::Slot { slot: 36, stack: Some(st), .. }) => {
                wear = st.component(damage).map(<[u8]>::to_vec);
            }
            Event::Entity(EntityEvent::Add(a)) if a.kind == item => item_add = Some(a.id),
            Event::Entity(EntityEvent::Data { id, values }) if Some(*id) == item_add => {
                item_meta =
                    values.iter().any(|(i, v)| *i == 8 && matches!(v, rc_proto_v777::entity::Meta::Item(Some(_))));
            }
            _ => {}
        }
        false
    });
    eprintln!("wear: damage {wear:?}, item {item_add:?} stack {item_meta}");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
    // One block broken: damage 1, a one-byte VarInt.
    assert_eq!(wear.as_deref(), Some(&[1u8][..]), "wear not sent");
    assert!(item_meta, "stack of the item on the ground not sent");
}

/// Packet trace of a thrown item (debugging the display of items on the ground).
#[test]
#[ignore]
fn trace_dropped_item() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = prep(&world, "s4trace", 0, "normal", &[("iron_pickaxe", 1), ("stone", 16)]);
    allow_commands(&dir);
    let data = std::sync::Arc::new(data);
    let (s, handle, _) = start_test(&dir, data.clone());
    s.link.send_carried_item(1).unwrap();
    // The slot change handled (barrier) before the throw, then 3 s of game time traced.
    run_ticks(&s, 1, |_| {});
    s.link.send_player_action(5, [0, 0, 0], 0, 0).unwrap();
    let item = kind_id(&data, "minecraft:item");
    let mut id = None;
    let t = Instant::now();
    drain_until(&s, 3, |e| {
        let Event::Entity(e) = e else { return false };
        let mine = match e {
            EntityEvent::Add(a) if a.kind == item => {
                id = Some(a.id);
                true
            }
            EntityEvent::Data { id: i, .. } | EntityEvent::Motion { id: i, .. } => Some(*i) == id,
            EntityEvent::Sync(p) => Some(p.id) == id,
            EntityEvent::Move(m) => Some(m.id) == id,
            EntityEvent::Remove(l) => id.is_some_and(|i| l.contains(&i)),
            _ => false,
        };
        if mine {
            eprintln!("{:.2} {e:?}", t.elapsed().as_secs_f32());
        }
        false
    });
    if id.is_none() {
        eprintln!("thrown item not announced within 3 s of game time");
    }
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- F03: slimes and cubes ----------

/// Player of the cube scenes (the cubes are in the same chunk).
const CUBE_PLAYER: [f64; 3] = [210.5, -59.0, 210.5];

/// Test world with the player at (210.5, −59, 210.5) and injected cubes; ids of the mobs
/// announced of a species.
fn cube_start(
    tag: &str,
    mode: i32,
    items: &[(&str, i32)],
    ents: &[Nbt],
) -> (std::path::PathBuf, rc_client::Session, crate::Handle, std::sync::Arc<rc_data::VersionData>) {
    let (world, data) = (test_world().unwrap(), rc_testdata::version_data().unwrap());
    let dir = prep(&world, tag, mode, "normal", items);
    move_player(&dir, CUBE_PLAYER);
    // Looking east (+x), horizontal.
    for e in std::fs::read_dir(dir.join("players").join("data")).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("dat") {
            let mut pl = crate::nbtio::read_dat(&p).unwrap();
            crate::nbtio::set(&mut pl, "Rotation", Nbt::List(vec![Nbt::Float(-90.0), Nbt::Float(0.0)]));
            std::fs::write(&p, crate::nbtio::gzip(&crate::nbtio::encode_root(&pl))).unwrap();
        }
    }
    inject(&dir, ents);
    allow_commands(&dir); // `run_ticks`
    let data = std::sync::Arc::new(data);
    let (s, handle, _) = start_test(&dir, data.clone());
    (dir, s, handle, data)
}

/// First announced mob of `kind`: waited for without a time budget (its chunk is read on a
/// separate thread, slower under load).
fn first_of(s: &rc_client::Session, kind: i32) -> Option<i32> {
    let mut id = None;
    wait_until(s, |e| {
        if let Event::Entity(EntityEvent::Add(a)) = e
            && a.kind == kind
        {
            id = Some(a.id);
            return true;
        }
        false
    });
    id
}

/// First health below 20 within `secs` of game time counted once the cubes' chunk is read.
fn first_health(s: &rc_client::Session, secs: u64) -> Option<f32> {
    let mut h = None;
    let mut on = |e: &Event| {
        if let Event::Health { health, .. } = e
            && *health < 20.0
        {
            h = Some(*health);
            return true;
        }
        false
    };
    let _ = wait_chunks_or(s, &chunks_around(CUBE_PLAYER, 0), &mut on) || drain_until(s, secs, &mut on);
    h
}

/// Survival, normal: a size-2 slime in contact hits for 2 (health 18); a size-2 magma cube
/// hits for 2 + 2 (health 16).
#[test]
fn cubes_contact_damage_by_size() {
    if test_world().is_none() || rc_testdata::version_data().is_none() {
        return;
    }
    for (id, want) in [("slime", 18.0), ("magma_cube", 16.0)] {
        // Without AI, a cube does no contact damage: AI kept.
        let e = mob_nbt(id, [211.8, -59.0, 210.5], vec![("Size".into(), Nbt::Int(1))]);
        let (dir, s, handle, _) = cube_start(&format!("f03{id}"), 0, &[], &[e]);
        let h = first_health(&s, 10);
        eprintln!("{id}: health {h:?}");
        s.link.disconnect();
        handle.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(h, Some(want), "{id}");
    }
}

/// Size-2 slime killed: two to four size-1 slimes are born at removal (20 ticks).
#[test]
fn slime_splits_on_death() {
    if test_world().is_none() || rc_testdata::version_data().is_none() {
        return;
    }
    let e = mob_nbt(
        "slime",
        [212.5, -59.0, 210.5],
        vec![("Size".into(), Nbt::Int(1)), ("Health".into(), Nbt::Float(1.0)), ("NoAI".into(), Nbt::Byte(1))],
    );
    let (dir, s, handle, data) = cube_start("f03split", 1, &[("diamond_sword", 1)], &[e]);
    let slime = kind_id(&data, "minecraft:slime");
    let id = first_of(&s, slime).expect("slime announced");
    run_ticks(&s, 10, |_| {});
    s.link.send_attack(id).unwrap();
    let mut dead = false;
    let mut born = 0;
    drain_until(&s, 4, |e| {
        match e {
            Event::Entity(EntityEvent::Event { id: i, event: 3 }) if *i == id => dead = true,
            Event::Entity(EntityEvent::Add(a)) if a.kind == slime => born += 1,
            _ => {}
        }
        false
    });
    eprintln!("dead {dead}, small {born}");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(dead, "slime not killed");
    assert!((2..=4).contains(&born), "split: {born}");
}

/// Sulfur cube: absorbs the TNT held out to it ("body" equipment), gives it back when sheared, then
/// goes into the bucket.
#[test]
fn sulfur_swallow_shear_bucket() {
    if test_world().is_none() || rc_testdata::version_data().is_none() {
        return;
    }
    let e = mob_nbt(
        "sulfur_cube",
        [212.5, -59.0, 210.5],
        vec![("Size".into(), Nbt::Int(1)), ("NoAI".into(), Nbt::Byte(1))],
    );
    let (dir, s, handle, data) = cube_start("f03sulfur", 0, &[("tnt", 2), ("shears", 1), ("bucket", 1)], &[e]);
    let cube = kind_id(&data, "minecraft:sulfur_cube");
    let item = kind_id(&data, "minecraft:item");
    let id = first_of(&s, cube).expect("cube announced");
    run_ticks(&s, 6, |_| {});
    let body = |s: &rc_client::Session| {
        let mut got = None;
        drain_until(s, 3, |e| {
            if let Event::Entity(EntityEvent::Equipment { id: i, slots }) = e
                && *i == id
                && let Some((_, st)) = slots.iter().find(|(k, _)| *k == 6)
            {
                got = Some(st.is_some());
                return true;
            }
            false
        });
        got
    };
    s.link.send_carried_item(0).unwrap();
    run_ticks(&s, 4, |_| {});
    s.link.send_interact(id, 0, [0.0, 0.25, 0.0], false).unwrap();
    let swallowed = body(&s);
    s.link.send_carried_item(1).unwrap();
    run_ticks(&s, 4, |_| {});
    s.link.send_interact(id, 0, [0.0, 0.25, 0.0], false).unwrap();
    let mut dropped = false;
    let mut emptied = None;
    drain_until(&s, 3, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == item => dropped = true,
            Event::Entity(EntityEvent::Equipment { id: i, slots }) if *i == id => {
                emptied = slots.iter().find(|(k, _)| *k == 6).map(|(_, st)| st.is_none());
            }
            _ => {}
        }
        dropped && emptied.is_some()
    });
    s.link.send_carried_item(2).unwrap();
    run_ticks(&s, 4, |_| {});
    s.link.send_interact(id, 0, [0.0, 0.25, 0.0], false).unwrap();
    let gone = drain_until(&s, 3, |e| matches!(e, Event::Entity(EntityEvent::Remove(l)) if l.contains(&id)));
    eprintln!("absorbed {swallowed:?}, dropped {dropped}, emptied {emptied:?}, bucket {gone}");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(swallowed, Some(true), "TNT not absorbed");
    assert!(dropped && emptied == Some(true), "shearing");
    assert!(gone, "bucket");
}

/// Full sulfur cube hit bare-handed: no damage (no "hurt"), it is thrown.
#[test]
fn sulfur_punch_bounces() {
    if test_world().is_none() || rc_testdata::version_data().is_none() {
        return;
    }
    let tnt = Nbt::Compound(vec![("id".into(), Nbt::String("minecraft:tnt".into())), ("count".into(), Nbt::Int(1))]);
    let e = mob_nbt(
        "sulfur_cube",
        [212.0, -59.0, 210.5],
        vec![("Size".into(), Nbt::Int(1)), ("equipment".into(), Nbt::Compound(vec![("body".into(), tnt)]))],
    );
    let (dir, s, handle, data) = cube_start("f03punch", 0, &[], &[e]);
    let cube = kind_id(&data, "minecraft:sulfur_cube");
    let id = first_of(&s, cube).expect("cube announced");
    let (mut hurt, mut moved) = (false, None);
    let mut on = |e: &Event| {
        match e {
            Event::Entity(EntityEvent::Damage(rc_proto_v777::entity::DamageEvent { id: i, .. })) if *i == id => hurt = true,
            Event::Entity(EntityEvent::Motion { id: i, velocity }) if *i == id && moved.is_none() => {
                moved = Some(*velocity)
            }
            _ => {}
        }
        false
    };
    // The ticks before the punch are watched like those after it.
    run_ticks(&s, 12, |e| {
        on(e);
    });
    s.link.send_attack(id).unwrap();
    drain_until(&s, 3, &mut on);
    eprintln!("hurt {hurt}, speed {moved:?}");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!hurt, "the full cube must not be hurt");
    let v = moved.expect("no knockback");
    assert!(v[0] > 0.1, "knockback towards +x expected: {v:?}");
}

/// F03 capture scene: player at (210.5, −59, 210.5) turned east, cubes of all
/// sizes in front of them (`cubes`), or a single full sulfur cube to punch (`cubes_punch`).
fn cubes_scene(dir: &std::path::Path, sc: &str) {
    move_player(dir, [210.5, -59.0, 210.5]);
    for e in std::fs::read_dir(dir.join("players").join("data")).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("dat") {
            let mut pl = crate::nbtio::read_dat(&p).unwrap();
            crate::nbtio::set(&mut pl, "Rotation", Nbt::List(vec![Nbt::Float(-90.0), Nbt::Float(15.0)]));
            std::fs::write(&p, crate::nbtio::gzip(&crate::nbtio::encode_root(&pl))).unwrap();
        }
    }
    let size = |n: i32| ("Size".to_owned(), Nbt::Int(n));
    let body = |id: &str| {
        let s =
            Nbt::Compound(vec![("id".into(), Nbt::String(format!("minecraft:{id}"))), ("count".into(), Nbt::Int(1))]);
        ("equipment".to_owned(), Nbt::Compound(vec![("body".into(), s)]))
    };
    let ents = if sc == "cubes_punch" {
        vec![mob_nbt("sulfur_cube", [212.3, -59.0, 210.5], vec![size(1), body("tnt")])]
    } else {
        vec![
            mob_nbt("slime", [214.5, -59.0, 207.5], vec![size(0)]),
            mob_nbt("slime", [216.0, -59.0, 209.0], vec![size(1)]),
            mob_nbt("slime", [220.0, -59.0, 212.0], vec![size(3)]),
            mob_nbt("magma_cube", [216.0, -59.0, 213.5], vec![size(1)]),
            mob_nbt("magma_cube", [214.0, -59.0, 215.0], vec![size(0)]),
            mob_nbt("sulfur_cube", [213.5, -59.0, 210.5], vec![size(1), body("tnt")]),
            mob_nbt("sulfur_cube", [214.0, -59.0, 212.0], vec![size(1), body("grass_block")]),
            mob_nbt("sulfur_cube", [213.0, -59.0, 208.5], vec![size(0), ("Age".into(), Nbt::Int(-24000))]),
        ]
    };
    inject(dir, &ents);
}
