//! What a frame-by-frame comparison with the game still showed: health and first direction of the
//! cubes, first moves of a rabbit, an ominous item spawner left to itself, the beam data of the
//! guardians, the draws of a blown-up TNT, movements too small to see. Fresh flat world each time.

use rc_proto_v777::entity::Meta;

use crate::blocks::probe::Probe;
use crate::mobs::mob::Mob;
use crate::mobs::species::Kind;
use crate::tests_g3f13::{finish, open, reopen};

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

fn game_ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn the(p: &Probe, k: Kind) -> &Mob {
    p.s.mobs.of_kind(k).next().unwrap_or_else(|| panic!("no {k:?}"))
}

/// The world saved, closed and opened again.
fn saved_and_reopened(p: Probe, dir: &std::path::Path) -> Probe {
    let mut p = p;
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);
    reopen(dir, data)
}

/// A mob read from a compound has the health of the maximum that compound gives it: all of it
/// without `Health`, never more. Before: a slime summoned by its size had 20 health points instead
/// of 1, 4 or 16, a zombie given 100 at most had 20, and a pig could be given 50 of its 10.
#[test]
fn a_mob_read_from_a_compound_has_the_health_its_maximum_allows() {
    let (mut p, dir) = open("cp02r-health");
    for (kind, data, health) in [
        (Kind::Slime, "", 1.0),
        (Kind::Slime, "Size:1,", 4.0),
        (Kind::MagmaCube, "Size:3,", 16.0),
        (Kind::SulfurCube, "Size:1,", 8.0),
        (Kind::Slime, "Size:3,Health:7.5f,", 7.5),
        (Kind::Zombie, "attributes:[{id:\"max_health\",base:100.0d}],", 100.0),
        (Kind::Pig, "Health:50.0f,", 10.0),
        (Kind::Pig, "", 10.0),
    ] {
        let name = kind.info().name;
        cmd(&mut p, &format!("summon {name} 4.5 -60 0.5 {{{data}NoAI:1b,PersistenceRequired:1b}}"));
        let m = the(&p, kind);
        assert_eq!(m.health, health, "{name} {{{data}}}");
        assert_eq!(m.get(9), Some(&Meta::Float(health)), "{name} {{{data}}}: health sent");
        let id = m.id;
        p.s.mobs.get_mut(id).expect("mob").removed = true;
        game_ticks(&mut p, 1);
    }
    finish(p, dir);
}

/// The health above the usual maximum that an effect allows is kept across a save: the effect's
/// modifier is written with the attribute, like the game, and the health is read after it.
#[test]
fn a_boosted_mob_keeps_its_health_across_a_save() {
    let (mut p, dir) = open("cp02r-boost");
    cmd(&mut p, "summon minecraft:zombie 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "effect give @e[type=minecraft:zombie] minecraft:health_boost infinite 4 true");
    let id = the(&p, Kind::Zombie).id;
    p.s.mobs.get_mut(id).expect("zombie").health = 40.0;
    let mut p = saved_and_reopened(p, &dir);
    let zombie = the(&p, Kind::Zombie);
    assert_eq!((zombie.health, zombie.max_health()), (40.0, 40.0));
    cmd(&mut p, "effect clear @e[type=minecraft:zombie]");
    assert_eq!((the(&p, Kind::Zombie).health, the(&p, Kind::Zombie).max_health()), (20.0, 20.0));
    finish(p, dir);
}
