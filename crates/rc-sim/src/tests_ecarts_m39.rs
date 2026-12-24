//! Mission M39: what the client is told of the world it enters, by a login or by a respawn (its
//! name, and the type it shares with others), and of the entities of the one it leaves. Fresh flat
//! world and a data pack: the 26.3 data cache and the client jar are required (absent: FAILURE).

use std::sync::Arc;

use rc_client::{EntityEvent, Event};

use crate::blocks::probe::Probe;
use crate::mobs::species::Kind;
use crate::newworld::{NewWorld, Preset, create_world};

/// World of the data pack, of the Nether's type and generator.
const MINE: &str = "x:mine";

fn open_with_the_mine(tag: &str) -> Probe {
    let data = Arc::new(rc_testdata::version_data().expect("M39 tests: 26.3 data cache missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m39-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    w.allow_commands = true;
    create_world(&dir, &data, &w).expect("world creation");
    for (path, text) in [
        ("pack.mcmeta", r#"{"pack":{"description":"M39","min_format":121,"max_format":121}}"#),
        (
            "data/x/dimension/mine.json",
            r#"{"type":"minecraft:the_nether","generator":{"type":"minecraft:noise","settings":"minecraft:nether","biome_source":{"type":"minecraft:multi_noise","preset":"minecraft:nether"}}}"#,
        ),
    ] {
        let file = dir.join("datapacks").join("p").join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
        std::fs::write(file, text).expect("pack file written");
    }
    crate::other_dimension_send_tests::open_world(&dir)
}

/// Travel into the data pack's world: the client is told its name and its type apart, with its
/// height. The old event only had the type: two worlds of one type were the same.
#[test]
fn a_change_of_world_tells_its_name_and_its_type() {
    let mut p = open_with_the_mine("travel");
    let events = crate::other_dimension_send_tests::run(&mut p, "execute in x:mine run tp @a 0.5 80 0.5");
    let told: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Respawn { spawn, height, dimension, .. } => {
                Some((spawn.dimension.as_str(), dimension.as_str(), height.min_y, height.height))
            }
            _ => None,
        })
        .collect();
    assert_eq!(told, [(MINE, "minecraft:the_nether", 0, 256)]);
}

/// The same on opening the save there.
#[test]
fn a_login_tells_the_name_and_the_type_of_the_world() {
    let mut p = open_with_the_mine("login");
    p.s.enter_world(MINE);
    p.s.join();
    let told: Vec<_> = p
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Joined { login, dimension, .. } => Some((login.spawn.dimension, dimension)),
            _ => None,
        })
        .collect();
    assert_eq!(told, [(MINE.to_owned(), "minecraft:the_nether".to_owned())]);
}

/// Runs a command as the server.
fn run(p: &mut Probe, text: &str) {
    let _ = crate::other_dimension_send_tests::run(p, text);
}

/// Complete server ticks, the events sent meanwhile.
fn ticks(p: &mut Probe, n: usize) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..n {
        p.s.poll_loader();
        p.s.game_tick();
        p.s.tick += 1;
        p.s.update_tracking();
        p.s.poll_gen();
        p.s.send_chunks();
        events.extend(p.take_events());
    }
    events
}

/// Every removal of an entity told in `events`, in order.
fn removals(events: &[Event]) -> Vec<i32> {
    let told = events.iter().filter_map(|e| match e {
        Event::Entity(EntityEvent::Remove(ids)) => Some(ids.iter().copied()),
        _ => None,
    });
    told.flatten().collect()
}

/// Flat world whose spawn point is far from the player, with one entity of each kind tracked by
/// distance next to it, all of them on its client: their names and ids.
fn with_entities_around(tag: &str) -> (Probe, std::path::PathBuf, Vec<(&'static str, i32)>) {
    let (mut p, dir) = crate::other_dimension_send_tests::new_world(tag);
    let mut shown = Vec::new();
    for command in [
        "gamerule respawn_radius 0",
        "setworldspawn 400 -60 0",
        "summon minecraft:cow 3.5 -60 3.5 {NoAI:1b,PersistenceRequired:1b}",
        "summon minecraft:minecart 5.5 -60 0.5",
        "summon minecraft:arrow 6.5 -40 3.5 {NoGravity:1b}",
        "summon minecraft:end_crystal 9.5 -60 9.5",
        "summon minecraft:area_effect_cloud 9.5 -60 3.5 {Radius:1f,Duration:2000}",
    ] {
        shown.extend(crate::other_dimension_send_tests::run(&mut p, command));
    }
    shown.extend(ticks(&mut p, 3));
    let s = &p.s;
    let ids = vec![
        ("cow", s.mobs.list.iter().find(|m| m.kind == Kind::Cow).expect("cow").id),
        ("minecart", s.carts.list.iter().flatten().next().expect("minecart").id),
        ("arrow", s.proj.list[0].id),
        ("crystal", s.mobs.end.crystals[0].id),
        ("cloud", s.proj.clouds[0].id),
    ];
    for (what, id) in &ids {
        let add = |e: &Event| matches!(e, Event::Entity(EntityEvent::Add(a)) if a.id == *id);
        assert!(shown.iter().any(add), "setup: the client was not shown the {what}");
    }
    (p, dir, ids)
}

/// The ids removed before the respawn of `events`.
fn removed_before_respawn(events: &[Event]) -> Vec<i32> {
    let respawn = events.iter().position(|e| matches!(e, Event::Respawn { .. })).expect("the respawn");
    removals(&events[..respawn])
}

/// Immediate respawn, far from the place of death: the player leaves the world before the respawn
/// reaches its client, which is told that everything it was shown there is gone. The client keeps
/// its entities through a respawn in the same world. Fails on the code before: only the items, the
/// orbs and the decorations were told, the rest stayed on its screen for good.
#[test]
fn a_respawn_at_once_takes_the_entities_of_the_place_of_death_away() {
    let (mut p, _dir, ids) = with_entities_around("m39-respawn-at-once");
    run(&mut p, "kill @p");
    p.s.perform_respawn();
    let events = p.take_events();
    let removed = removed_before_respawn(&events);
    for (what, id) in ids {
        assert_eq!(removed.iter().filter(|r| **r == id).count(), 1, "the {what} in {removed:?}");
    }
}

/// Death left to its end: the removal of the player tells each of them once, the tracking pass that
/// follows and the respawn do not say it again.
#[test]
fn a_dead_player_is_told_once_what_it_no_longer_sees() {
    let (mut p, _dir, ids) = with_entities_around("m39-told-once");
    run(&mut p, "kill @p");
    let mut events = ticks(&mut p, 25);
    assert!(p.s.life.vit.removed_after_death());
    p.s.perform_respawn();
    events.extend(p.take_events());
    let removed = removed_before_respawn(&events);
    for (what, id) in ids {
        assert_eq!(removed.iter().filter(|r| **r == id).count(), 1, "the {what} in {removed:?}");
    }
}

/// The respawn after the end credits, when the player comes back in the world it was in.
#[test]
fn the_end_credits_in_the_same_world_take_its_entities_away() {
    let (mut p, _dir, ids) = with_entities_around("m39-credits");
    p.s.dims.won_game = true;
    p.s.respawn_after_credits();
    let events = p.take_events();
    let removed = removed_before_respawn(&events);
    for (what, id) in ids {
        assert!(removed.contains(&id), "the {what} in {removed:?}");
    }
}

/// The bobber of a player that respawns at once goes with the old player, and its client is told.
/// Fails on the code before: it was dropped without a word.
#[test]
fn a_respawn_at_once_takes_the_bobber_away() {
    let (mut p, _dir) = crate::other_dimension_send_tests::new_world("m39-bobber");
    ticks(&mut p, 2); // the client holds the chunks around
    run(&mut p, "item replace entity @p weapon.mainhand with minecraft:fishing_rod");
    assert!(p.s.fishing_rod_use(0));
    let bobber = p.s.own_hook().expect("setup: line cast").p.id;
    run(&mut p, "kill @p");
    p.s.perform_respawn();
    assert!(p.s.own_hook().is_none());
    let removed = removed_before_respawn(&p.take_events());
    assert!(removed.contains(&bobber), "the bobber {bobber} in {removed:?}");
}
