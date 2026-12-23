//! The oldest worlds (1.2.1 to 1.12.2), beyond the comparisons with the official game's conversion of
//! `tests_ecarts_am5`: what the running game does with what the conversion leaves to it.

use super::tests_ecarts_am5::{cases, written};
use super::*;
use crate::blocks::probe::{Probe, state_string};
use crate::commands::cmds_s9e::Services;
use crate::level::Level;
use crate::old_world_tests::snbt;

/// Before 1.13, how a block joins its neighbours was not saved: the blocks of a world of 1.12.2 join
/// again once the chunks around are there, over the edge of their chunk too. The old code refused the
/// world.
#[test]
fn blocks_of_1_12_join_again() {
    let Some(data) = rc_testdata::version_data().map(std::sync::Arc::new) else { return };
    let case = cases().into_iter().find(|case| case.name == "world_1343_flat").expect("the world of 1.12.2");
    let world = written(&case, "joined");
    unattended(&world).expect("upgraded");
    let mut p = Probe::open(&world, data);
    let around: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
    p.s.load_now(&around);
    p.s.wake_chunks();
    for (at, expected) in [
        // Two fences, then one and that of the next chunk.
        ([2, 4, 14], "oak_fence[east=true,north=false,south=false,waterlogged=false,west=false]"),
        ([3, 4, 14], "oak_fence[east=false,north=false,south=false,waterlogged=false,west=true]"),
        ([15, 4, 5], "oak_fence[east=true,north=false,south=false,waterlogged=false,west=false]"),
        ([16, 4, 5], "oak_fence[east=false,north=false,south=false,waterlogged=false,west=true]"),
        ([5, 4, 14], "redstone_wire[east=side,north=none,power=7,south=none,west=side]"),
        ([8, 4, 13], "oak_stairs[facing=south,half=bottom,shape=outer_left,waterlogged=false]"),
        ([8, 4, 14], "oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]"),
        // Said by the other half, or by the block entity, and found again as the file is converted.
        ([0, 5, 6], "oak_door[facing=south,half=upper,hinge=left,open=false,powered=false]"),
        ([0, 5, 8], "lilac[half=upper]"),
        ([13, 4, 2], "blue_bed[facing=north,occupied=false,part=head]"),
        ([0, 4, 4], "potted_spruce_sapling"),
    ] {
        assert_eq!(state_string(&p.s, p.s.get(at)), format!("minecraft:{expected}"), "{at:?}");
    }
    drop(p);
    let _ = std::fs::remove_dir_all(world.ancestors().nth(2).unwrap());
}

/// An animal tamed before 1.8 knows its owner by name: it belongs to that player again, and is saved
/// with the player's identifier. The old code read an animal without an owner, wild.
#[test]
fn animals_tamed_before_1_8_keep_their_owner() {
    let (mut p, dir) = crate::tests_g3f13::open("am7-owners");
    p.s.cmd.s9.profiles.services = Services {
        id_by_name: |name| (name == "known").then(|| (0x1234, "Known".to_owned())),
        profile: |_| None,
    };
    let host = p.s.uuid;
    let name = p.s.name.to_uppercase();
    let cases = [
        ("wolf", &name[..], Some(host)),
        ("wolf", "Known", Some(0x1234)),
        ("cat", "Somebody", Some(rc_client::offline_uuid("somebody"))),
        ("horse", "00000000-0000-0000-0000-000000000007", Some(7)),
        ("wolf", "", None),
        ("wolf", "longer than any name", None),
    ];
    for (n, (kind, owner, expected)) in cases.into_iter().enumerate() {
        let animal = snbt(&format!(
            r#"{{id: "minecraft:{kind}", UUID: [I; 9, 0, 0, {n}], Pos: [8.5d, 64.0d, 8.5d], Owner: "{owner}", Sitting: 1b, Tame: 1b,
                Health: 8.0f}}"#
        ));
        let id = p.s.adopt_with_passengers(9_000 + n as i32, &animal, None).expect("an animal");
        let mob = p.s.mob_ref(id).expect("the animal");
        assert_eq!(nbtio::uuid(p.s.mob_nbt(mob).get("Owner")), expected, "{kind} of {owner:?}");
        assert!(kind == "horse" || mob.tame == expected.is_some(), "{kind} of {owner:?}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// A guardian that does nothing new has nothing to send. The old code wrote the values of an animal
/// over its own, then its own again, and sent them at every tick: the beam started over each time.
#[test]
fn a_guardian_sends_its_values_once() {
    use crate::mobs::species::Kind;
    let (mut p, dir) = crate::tests_g3f13::open("am7-guardian");
    for kind in [Kind::Guardian, Kind::ElderGuardian] {
        let mut mob = p.s.new_mob(kind, [8.5, 64.0, 8.5], 0.0);
        mob.sync_data();
        let _ = mob.take_dirty();
        mob.sync_data();
        assert!(mob.take_dirty().is_empty(), "{kind:?}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// The field `path` leads to.
fn at_mut<'a>(root: &'a mut Nbt, path: &[&str]) -> &'a mut Nbt {
    path.iter().fold(root, |at, key| nbtio::get_mut(at, key).unwrap_or_else(|| panic!("{key}")))
}

/// The player of a world of 1.2.1 has no identifier: the host takes over their file, but stays who
/// their account says, for the animals they tamed, the name cache, the statistics and `level.dat`
/// alike. The old code gave the host the empty identifier the conversion writes for want of one. A
/// stack of an item gone since is lost, as in the game: the old code kept it, unseen, in its slot.
#[test]
fn the_host_of_a_world_without_identifiers_keeps_their_own() {
    let Some(data) = rc_testdata::version_data().map(std::sync::Arc::new) else { return };
    let mut case = cases().into_iter().find(|case| case.name == "world_-1_flat").expect("the world of 1.2.1");
    let level = at_mut(&mut case.files, &["region/r.0.0.mca", "0 0", "Level"]);
    let wolf = snbt(
        r#"{id: "Wolf", Pos: [9.5d, 4.0d, 6.5d], Motion: [0.0d, 0.0d, 0.0d], Rotation: [0.0f, 0.0f], OnGround: 1b, Air: 300s,
            Fire: -1s, FallDistance: 0.0f, Health: 20s, Age: 0, Owner: "AgentSolo", Sitting: 1b, Angry: 0b}"#,
    );
    let Nbt::List(entities) = at_mut(level, &["Entities"]) else { panic!("entities") };
    entities.push(wolf);
    let Nbt::List(blocks) = at_mut(level, &["TileEntities"]) else { panic!("block entities") };
    let chest = blocks.iter_mut().find(|b| b.get("id").and_then(Nbt::as_str) == Some("Chest")).expect("a chest");
    let Nbt::List(items) = at_mut(chest, &["Items"]) else { panic!("its items") };
    items.push(snbt("{Slot: 4b, id: 43s, Count: 3b, Damage: 0s}"));
    let world = written(&case, "host");
    let (host, nobody) = (rc_client::offline_uuid("AgentSolo"), 0);

    let (session, handle, _) = crate::tests::start_test(&world, data.clone());
    crate::tests::wait_ticks(&session, 40);
    session.link.disconnect();
    handle.wait();

    assert_eq!(Level::read(&world).unwrap().singleplayer_uuid, Some(host));
    let player = crate::player::PlayerData::read(&world, host).expect("player read");
    assert!(player.exists, "saved under the host's identifier");
    assert_eq!(nbtio::uuid(player.root.get("UUID")), Some(host));
    let in_hotbar = |i: usize| player.slots[36 + i].as_ref().map(|stack| (&stack.id[..], stack.count));
    assert_eq!((in_hotbar(0), in_hotbar(1)), (Some(("minecraft:diamond_pickaxe", 1)), Some(("minecraft:red_wool", 16))));
    assert_eq!((in_hotbar(8), player.xp_level), (None, 30));
    let saved_slots: Vec<i64> = nbtio::list(player.root.get("Inventory")).iter().filter_map(|s| nbtio::int(s, "Slot")).collect();
    assert_eq!(saved_slots, [0, 1, 2, 3, 4, 5, 6, 7]);
    for id in [host, nobody] {
        let stats = world.join("players").join("stats").join(format!("{}.json", nbtio::uuid_text(id)));
        assert_eq!(stats.is_file(), id == host, "{}", stats.display());
    }
    let names = std::fs::read_to_string(world.ancestors().nth(2).unwrap().join("usercache.json")).expect("the name cache");
    assert!(names.contains(&nbtio::uuid_text(host)) && !names.contains(&nbtio::uuid_text(nobody)), "{names}");

    let chunk = |kind: &str| {
        let path = world.join(format!("dimensions/minecraft/overworld/{kind}/r.0.0.mca"));
        nbtio::parse_root(&crate::old_world_tests::read_raw(&path, (0, 0)).expect("the first chunk")).unwrap()
    };
    let of = |list: &[Nbt], id: &str| list.iter().find(|e| e.get("id").and_then(Nbt::as_str) == Some(id)).cloned();
    let wolf = of(nbtio::list(chunk("entities").get("Entities")), "minecraft:wolf").expect("the wolf");
    assert_eq!(nbtio::uuid(wolf.get("Owner")), Some(host), "{wolf:?}");
    let chest = of(nbtio::list(chunk("region").get("block_entities")), "minecraft:chest").expect("the chest");
    let kept: Vec<i64> = nbtio::list(chest.get("Items")).iter().filter_map(|s| nbtio::int(s, "Slot")).collect();
    assert_eq!(kept, [0, 1, 2, 3], "{chest:?}");
    let _ = std::fs::remove_dir_all(world.ancestors().nth(2).unwrap());
}

/// A world last played by another account: its player's file is taken over, not who they are.
#[test]
fn the_file_of_the_last_owner_is_taken_over() {
    let (p, dir) = crate::tests_g3f13::open("am7-owner");
    let data = p.s.data.clone();
    drop(p);
    let (owner, host) = (0x0123_4567_89ab_4cde_8123_4567_89ab_cdef_u128, rc_client::offline_uuid("AgentSolo"));
    let mut level = nbtio::read_dat(&dir.join("level.dat")).unwrap();
    nbtio::set(nbtio::get_mut(&mut level, "Data").expect("Data"), "singleplayer_uuid", nbtio::uuid_nbt(owner));
    std::fs::write(dir.join("level.dat"), nbtio::gzip(&nbtio::encode_root(&level))).unwrap();
    let file = |id: u128| dir.join("players").join("data").join(format!("{}.dat", nbtio::uuid_text(id)));
    let theirs = Nbt::Compound(vec![
        ("DataVersion".into(), Nbt::Int(CURRENT_VERSION)),
        ("UUID".into(), nbtio::uuid_nbt(owner)),
        ("XpLevel".into(), Nbt::Int(12)),
    ]);
    std::fs::create_dir_all(file(owner).parent().unwrap()).unwrap();
    std::fs::write(file(owner), nbtio::gzip(&nbtio::encode_root(&theirs))).unwrap();
    // A file of the host's own, from before: not read.
    let mut older = theirs.clone();
    nbtio::set(&mut older, "XpLevel", Nbt::Int(3));
    std::fs::write(file(host), nbtio::gzip(&nbtio::encode_root(&older))).unwrap();

    let (session, handle, _) = crate::tests::start_test(&dir, data);
    session.link.disconnect();
    handle.wait();
    let saved = nbtio::read_dat(&file(host)).unwrap();
    assert_eq!((nbtio::int(&saved, "XpLevel"), nbtio::uuid(saved.get("UUID"))), (Some(12), Some(host)));
    assert_eq!(Level::read(&dir).unwrap().singleplayer_uuid, Some(host));
    assert_eq!(nbtio::read_dat(&file(owner)).unwrap(), theirs, "the other account's file is left alone");
    let _ = std::fs::remove_dir_all(dir);
}

fn stats_file(world: &Path, name: &str) -> PathBuf {
    world.join("players").join("stats").join(format!("{name}.json"))
}

/// Times a player jumped, by the statistics file `name`.
fn jumps(world: &Path, name: &str) -> Option<i64> {
    let stats: serde_json::Value = serde_json::from_slice(&std::fs::read(stats_file(world, name)).ok()?).ok()?;
    stats["stats"]["minecraft:custom"]["minecraft:jump"].as_i64()
}

/// Before 1.7.6 the statistics had the player's name: the host's and a guest's go on, under their
/// identifier. The old code started them over, and saved the empty ones. A name with a capital is not
/// looked for, as in the game.
#[test]
fn statistics_under_a_name_go_on() {
    let Some(data) = rc_testdata::version_data().map(std::sync::Arc::new) else { return };
    let mut case = cases().into_iter().find(|case| case.name == "world_-1_flat").expect("the world of 1.2.1");
    for (name, count) in [("host_1", 4), ("guest-2", 5), ("Guest3", 6)] {
        nbtio::set(&mut case.files, &format!("stats/{name}.json"), Nbt::String(format!(r#"{{"stat.jump":{count}}}"#)));
    }
    let world = written(&case, "stats");
    let id = |name: &str| nbtio::uuid_text(rc_client::offline_uuid(name));

    let (session, handle, _) = crate::tests::start_test_as("host_1", &world, data.clone());
    session.link.disconnect();
    handle.wait();
    assert_eq!(jumps(&world, &id("host_1")), Some(4));
    assert!(!stats_file(&world, "host_1").exists());

    let mut p = Probe::open(&world, data);
    let mut guest = |name: &str| {
        let guest = p.s.new_player_ctx(name, rc_client::offline_uuid(name), 2, 0, None).expect("a guest");
        guest.prog.stats.get("minecraft:custom", "minecraft:jump")
    };
    assert_eq!((guest("guest-2"), guest("Guest3")), (5, 0));
    assert!(stats_file(&world, &id("guest-2")).is_file() && !stats_file(&world, "guest-2").exists());
    assert!(stats_file(&world, "Guest3").is_file());
    drop(p);
    let _ = std::fs::remove_dir_all(world.ancestors().nth(2).unwrap());
}

/// The identifier's file goes first; the name's is then left alone.
#[test]
fn statistics_under_the_identifier_go_first() {
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-am7-both-stats-{}", std::process::id())));
    let uuid = rc_client::offline_uuid("host_1");
    std::fs::create_dir_all(world.join("players/stats")).unwrap();
    let old = r#"{"stat.jump":4}"#;
    std::fs::write(stats_file(&world, "host_1"), old).unwrap();
    std::fs::write(stats_file(&world, &nbtio::uuid_text(uuid)), r#"{"stat.jump":7}"#).unwrap();
    let stats = crate::stats::Stats::read(&world, uuid, "host_1").expect("statistics");
    assert_eq!(stats.get("minecraft:custom", "minecraft:jump"), 7);
    assert_eq!(std::fs::read_to_string(stats_file(&world, "host_1")).unwrap(), old);
}

/// A name's file that cannot be renamed (held open by another program) is read, and goes on being the
/// player's.
#[cfg(windows)]
#[test]
fn statistics_that_cannot_be_renamed_stay_under_the_name() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-am7-held-stats-{}", std::process::id())));
    let uuid = rc_client::offline_uuid("host_1");
    std::fs::create_dir_all(world.join("players/stats")).unwrap();
    let file = stats_file(&world, "host_1");
    std::fs::write(&file, r#"{"stat.jump":4}"#).unwrap();
    // Shared for reading and writing, not for renaming.
    let held = std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&file).unwrap();
    let stats = crate::stats::Stats::read(&world, uuid, "host_1").expect("statistics");
    drop(held);
    assert_eq!((stats.get("minecraft:custom", "minecraft:jump"), &stats.path), (4, &file));
    assert!(!stats_file(&world, &nbtio::uuid_text(uuid)).exists());
}
