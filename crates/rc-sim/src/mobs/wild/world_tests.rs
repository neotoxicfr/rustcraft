//! Family F11 end to end on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`, flat map):
//! exit and entry of a hive, bee sting, berry picking by the
//! fox, bamboo given to the panda, save.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;
use rc_proto_v777::play::SoundRef;

use super::super::tests::{drain_until, kind_id, prep, run_ticks};
use crate::tests::{copy_dir, start_test, test_world};

/// Copy of the world, commands allowed.
fn wild_prep(world: &std::path::Path, tag: &str, mode: i32, diff: &str, items: &[(&str, i32)]) -> std::path::PathBuf {
    let dir = prep(world, tag, mode, diff, items);
    let lp = dir.join("level.dat");
    let mut root = crate::nbtio::read_dat(&lp).unwrap();
    if let Some(d) = crate::nbtio::get_mut(&mut root, "Data") {
        crate::nbtio::set(d, "allowCommands", Nbt::Byte(1));
    }
    std::fs::write(&lp, crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).unwrap();
    dir
}

/// Commands are handled in order with the other packets: no pause needed after one.
fn cmd(s: &rc_client::Session, c: &str) {
    s.link.send_command(c).unwrap();
}

/// Chunks loaded (then 50 ticks of play, in ticks rather than a sleep: under load, a sleep covers
/// fewer of them), day and fair weather.
fn settle(s: &rc_client::Session, pos: [f64; 3]) {
    super::super::tests::settle(s, pos, 50);
    cmd(s, "time set 1000");
    cmd(s, "weather clear");
}

fn entry_id(data: &rc_data::VersionData, registry: &str, name: &str) -> i32 {
    data.registry(registry).unwrap().entries.iter().position(|e| e == name).unwrap() as i32
}

fn sound_id(data: &rc_data::VersionData, name: &str) -> i32 {
    entry_id(data, "minecraft:sound_event", name)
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

fn block(p: [f64; 3], dx: i32, dy: i32, dz: i32) -> [i32; 3] {
    [p[0].floor() as i32 + dx, p[1].floor() as i32 + dy, p[2].floor() as i32 + dz]
}

/// State `e` announces for the block at `at` (alone or among the changes of its section).
fn state_sent(e: &Event, at: [i32; 3]) -> Option<u32> {
    match e {
        Event::BlockUpdate { pos, state } if [pos.x, pos.y, pos.z] == at => Some(*state),
        Event::SectionUpdate { section, changes } if *section == at.map(|v| v >> 4) => {
            let local = (((at[1] & 15) << 8) | ((at[2] & 15) << 4) | (at[0] & 15)) as u16;
            changes.iter().find(|c| c.0 == local).map(|c| c.1)
        }
        _ => None,
    }
}

/// Occupants of the hive at `h` in the saved world.
fn saved_bees(dir: &std::path::Path, h: [i32; 3]) -> Vec<Nbt> {
    let (cx, cz) = (h[0] >> 4, h[2] >> 4);
    let regions = crate::world::dimension_dir(dir, "minecraft:overworld").join("region");
    let mut region =
        crate::region::RegionFile::open(&regions.join(crate::region::region_name(cx, cz)), false).expect("region");
    let chunk = region.read(crate::region::local_index(cx, cz), cx, cz).expect("chunk read").expect("chunk saved");
    let root = crate::nbtio::parse_root(&chunk).expect("chunk NBT");
    let at = h.map(|v| Some(i64::from(v)));
    let hive = crate::nbtio::list(root.get("block_entities"))
        .iter()
        .find(|b| ["x", "y", "z"].map(|k| crate::nbtio::int(b, k)) == at)
        .expect("hive saved");
    crate::nbtio::list(hive.get("bees")).to_vec()
}

/// Hive at the deadline: the bee exits (without gravity, exit sound); a nectar-laden bee attached to
/// the hive goes back in (removed from the world, entry sound), then the hive is
/// saved with its occupant.
#[test]
fn bee_leaves_and_enters_hive() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = wild_prep(&world, "f11hive", 1, "peaceful", &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let h = block(p.pos, 4, 0, 0);
    cmd(
        &s,
        &format!(
            "setblock {} {} {} minecraft:beehive[facing=east]{{bees:[{{entity_data:{{id:\"minecraft:bee\"}},ticks_in_hive:598,min_ticks_in_hive:600}}]}}",
            h[0], h[1], h[2]
        ),
    );
    let k = kind_id(&data, "minecraft:bee");
    let exit = sound_id(&data, "minecraft:block.beehive.exit");
    let (mut bee, mut floats, mut snd) = (None, false, false);
    drain_until(&s, 10, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == k => bee = Some(a.id),
            Event::Entity(EntityEvent::Data { id, values }) if Some(*id) == bee => {
                floats |= values.iter().any(|(i, v)| *i == 5 && *v == Meta::Bool(true));
            }
            Event::Sound(sp) if sp.sound == SoundRef::Id(exit) => snd = true,
            _ => {}
        }
        bee.is_some() && floats && snd
    });
    eprintln!("exit: bee {bee:?}, without gravity {floats}, sound {snd}");
    assert!(bee.is_some() && floats && snd, "the bee does not leave the hive");
    // Nectar-laden bee, hive retained, right in front: it goes back in.
    cmd(
        &s,
        &format!(
            "summon minecraft:bee {} {} {} {{HasNectar:1b,hive_pos:[I;{},{},{}]}}",
            f64::from(h[0]) + 1.6,
            f64::from(h[1]) + 0.3,
            f64::from(h[2]) + 0.5,
            h[0],
            h[1],
            h[2]
        ),
    );
    let enter = sound_id(&data, "minecraft:block.beehive.enter");
    let mut second = None;
    let (mut gone, mut esnd) = (false, false);
    drain_until(&s, 20, |e| {
        match e {
            Event::Entity(EntityEvent::Add(a)) if a.kind == k && second.is_none() => second = Some(a.id),
            Event::Entity(EntityEvent::Remove(l)) if second.is_some_and(|b| l.contains(&b)) => gone = true,
            Event::Sound(sp) if sp.sound == SoundRef::Id(enter) => esnd = true,
            _ => {}
        }
        esnd && (second.is_none() || gone)
    });
    // The mob that enters on its first tick is never announced (tracking at the end of the tick).
    eprintln!("entry: bee {second:?}, removed {gone}, sound {esnd}");
    assert!(esnd && (second.is_none() || gone), "the nectar-laden bee does not go in");
    s.link.disconnect();
    handle.wait();
    let bees = saved_bees(&dir, h);
    assert_eq!(bees.len(), 1, "occupants saved: {bees:?}");
    let bee = bees[0].get("entity_data").expect("bee data");
    assert_eq!(bee.get("id").and_then(Nbt::as_str), Some("minecraft:bee"));
    assert_eq!(crate::nbtio::int(bee, "HasNectar"), Some(1), "nectar lost: {bee:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Survival (normal): the hit bee gets angry, stings the player (sound, poisoned for 10 s),
/// then carries the "has stung" flag.
#[test]
fn bee_stings_player() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = wild_prep(&world, "f11sting", 0, "normal", &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(&s, &format!("summon minecraft:bee {} {} {}", p.pos[0] + 1.5, p.pos[1] + 1.0, p.pos[2]));
    let bee = added(&s, &data, "minecraft:bee");
    run_ticks(&s, 6, |_| {});
    s.link.send_attack(bee).unwrap();
    let sting = sound_id(&data, "minecraft:entity.bee.sting");
    let poison = entry_id(&data, "minecraft:mob_effect", "minecraft:poison");
    let (mut stung, mut flag, mut stinger, mut poisoned) = (false, false, false, None);
    drain_until(&s, 20, |e| {
        match e {
            Event::Sound(sp) if sp.sound == SoundRef::Id(sting) => stung = true,
            Event::Entity(EntityEvent::Data { id, values }) if *id == bee => {
                flag |= values.iter().any(|(i, v)| *i == 18 && matches!(v, Meta::Byte(b) if b & 4 != 0));
            }
            Event::Entity(EntityEvent::Data { values, .. }) => {
                stinger |= values.iter().any(|(i, v)| *i == 13 && *v == Meta::Int(1));
            }
            // Only the player's own effects are sent to it.
            Event::Entity(EntityEvent::Effect { effect, amplifier, duration, .. }) if *effect == poison => {
                poisoned = Some((*amplifier, *duration));
            }
            _ => {}
        }
        stung && flag && stinger && poisoned.is_some()
    });
    eprintln!("sting: sound {stung}, flag {flag}, stinger {stinger}, poison {poisoned:?}");
    assert!(stung && flag, "the bee does not sting");
    assert_eq!(poisoned, Some((0, 200)), "poison of the player");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Creative: the fox goes to the ripe bush, picks (one berry in mouth, bush at age 1).
#[test]
fn fox_picks_berries() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = wild_prep(&world, "f11fox", 1, "peaceful", &[]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    // Night: by day, the fox looks for shelter (random dark cell) before the berries.
    cmd(&s, "time set 18000");
    let b = block(p.pos, 5, 0, 3);
    cmd(&s, &format!("setblock {} {} {} minecraft:sweet_berry_bush[age=3]", b[0], b[1], b[2]));
    cmd(&s, &format!("summon minecraft:fox {} {} {}", p.pos[0] + 2.5, p.pos[1], p.pos[2] - 2.0));
    let fox = added(&s, &data, "minecraft:fox");
    let berries = entry_id(&data, "minecraft:item", "minecraft:sweet_berries");
    let picked_bush = |state: u32| {
        data.block_of(state).is_some_and(|b| b.name == "minecraft:sweet_berry_bush")
            && data.state_properties(state).any(|p| p == ("age", "1"))
    };
    let (mut mouth, mut picked) = (false, false);
    drain_until(&s, 40, |e| {
        match e {
            Event::Entity(EntityEvent::Equipment { id, slots }) if *id == fox => {
                mouth |= slots.iter().any(|(k, st)| *k == 0 && st.as_ref().is_some_and(|st| st.item == berries));
            }
            _ => picked |= state_sent(e, b).is_some_and(picked_bush),
        }
        mouth && picked
    });
    eprintln!("fox: berry in mouth {mouth}, bush picked {picked}");
    assert!(mouth && picked, "the fox does not pick");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Creative: lazy panda (genes read back), bamboo: love, then sitting to eat.
#[test]
fn panda_eats_bamboo() {
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = wild_prep(&world, "f11panda", 1, "peaceful", &[("bamboo", 16)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    cmd(
        &s,
        &format!(
            "summon minecraft:panda {} {} {} {{MainGene:\"lazy\",HiddenGene:\"lazy\"}}",
            p.pos[0] + 2.0,
            p.pos[1],
            p.pos[2]
        ),
    );
    let panda = added(&s, &data, "minecraft:panda");
    let (mut lazy, mut love, mut sit, mut eat) = (false, false, false, false);
    let mut on = |e: &Event| {
        match e {
            Event::Entity(EntityEvent::Event { id, event: 18 }) if *id == panda => love = true,
            Event::Entity(EntityEvent::Data { id, values }) if *id == panda => {
                lazy |= values.iter().any(|(i, v)| *i == 21 && *v == Meta::Byte(1));
                if !sit && values.iter().any(|(i, v)| *i == 23 && matches!(v, Meta::Byte(b) if b & 8 != 0)) {
                    sit = true;
                    // The bamboo starts both at once: later, a panda sitting with an item may also
                    // start to eat by itself.
                    eat = values.iter().any(|(i, v)| *i == 20 && matches!(v, Meta::Int(n) if *n > 0));
                }
            }
            _ => {}
        }
        false
    };
    s.link.send_carried_item(0).unwrap();
    // The genes come with the panda's first data, right after its announcement: seen here too.
    run_ticks(&s, 6, |e| {
        on(e);
    });
    for _ in 0..3 {
        s.link.send_interact(panda, 0, [0.0, 0.5, 0.0], false).unwrap();
        drain_until(&s, 2, &mut on);
    }
    eprintln!("panda: lazy {lazy}, love {love}, sitting {sit}, eating {eat}");
    assert!(lazy && love && sit && eat, "panda: bamboo without effect");
    s.link.disconnect();
    handle.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Publishes the world prepared in `from` as the new folder `dest`. Creating the folder checks and
/// reserves the name in one step: one that exists is refused, left as it was. Copied, not renamed:
/// the temporary folder may be on another volume.
fn publish_world(from: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir(dest)?;
    copy_dir(from, dest);
    Ok(())
}

#[test]
fn demo_world_never_replaces_an_existing_folder() {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-wild-demo-{}", std::process::id())));
    let (made, taken, new) = (root.join("made"), root.join("taken"), root.join("new"));
    for (dir, text) in [(&made, "made"), (&taken, "kept")] {
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data").join("level.dat"), text).unwrap();
    }
    let read = |dir: &std::path::Path| std::fs::read_to_string(dir.join("data").join("level.dat")).unwrap();
    let refused = publish_world(&made, &taken).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(read(&taken), "kept");
    publish_world(&made, &new).unwrap();
    assert_eq!(read(&new), "made");
}

/// Demo world (`RUSTCRAFT_WILD_MOBS_DEMO_DEST=<folder to create>`, `RUSTCRAFT_WILD_MOBS_DEMO_AI=1`:
/// AI active): hive and flowers, bees, red and snow foxes, pandas of several genes, ripe bush.
#[test]
#[ignore]
fn prep_wild_mobs_world() {
    let Ok(out) = std::env::var("RUSTCRAFT_WILD_MOBS_DEMO_DEST") else { return };
    let (Some(world), Some(data)) = (test_world(), rc_testdata::version_data()) else { return };
    let dir = wild_prep(&world, "wildmobsdemo", 1, "peaceful", &[("bamboo", 16), ("sweet_berries", 16)]);
    let data = std::sync::Arc::new(data);
    let (s, handle, p) = start_test(&dir, data.clone());
    settle(&s, p.pos);
    let (x, y, z) = (p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32);
    let ai = if std::env::var_os("RUSTCRAFT_WILD_MOBS_DEMO_AI").is_some() { 0 } else { 1 };
    cmd(&s, &format!("setblock {} {} {} minecraft:beehive[facing=west,honey_level=5]", x + 7, y + 1, z - 3));
    cmd(&s, &format!("setblock {} {} {} minecraft:oak_log", x + 7, y, z - 3));
    for (dx, dz, f) in [(5, -5, "poppy"), (6, -5, "dandelion"), (4, -4, "cornflower"), (8, -5, "allium")] {
        cmd(&s, &format!("setblock {} {} {} minecraft:{f}", x + dx, y, z + dz));
    }
    cmd(&s, &format!("setblock {} {} {} minecraft:sweet_berry_bush[age=3]", x + 4, y, z + 4));
    let w = |dx: f64, dy: f64, dz: f64| (f64::from(x) + dx, f64::from(y) + dy, f64::from(z) + dz);
    let mobs = [
        ("bee", w(5.5, 1.2, -3.0), ",HasNectar:1b"),
        ("bee", w(4.0, 1.6, -1.5), ""),
        ("fox", w(4.5, 0.0, 1.5), ""),
        ("fox", w(6.0, 0.0, 3.0), ",Type:\"snow\""),
        ("fox", w(3.5, 0.0, 3.5), ",Sleeping:1b,Age:-24000"),
        ("panda", w(9.0, 0.0, -0.5), ",MainGene:\"normal\",HiddenGene:\"normal\""),
        ("panda", w(9.5, 0.0, 3.0), ",MainGene:\"brown\",HiddenGene:\"brown\""),
        ("panda", w(7.0, 0.0, 5.5), ",MainGene:\"playful\",HiddenGene:\"normal\",Age:-24000"),
    ];
    for (k, (mx, my, mz), extra) in mobs {
        cmd(
            &s,
            &format!(
                "summon minecraft:{k} {mx} {my} {mz} {{NoAI:{ai}b,PersistenceRequired:1b,Rotation:[90f,0f]{extra}}}"
            ),
        );
    }
    cmd(&s, &format!("tp @s {} {} {} -90 25", f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5));
    // Every command above handled, then the scene settled.
    run_ticks(&s, 30, |_| {});
    s.link.disconnect();
    handle.wait();
    publish_world(&dir, out.as_ref()).unwrap_or_else(|e| panic!("{out}: {e}"));
    eprintln!("world prepared: {out}");
}
