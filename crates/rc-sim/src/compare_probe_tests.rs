//! The comparison probe itself (`compare_probe.rs`): the same record at every run, seeds and numbers
//! as asked, imposed values on every generator of a level, mistakes reported.

use std::path::PathBuf;
use std::sync::Arc;

use crate::compare_probe::play;
use crate::mobs::jrand::JRand;
use crate::newworld::{NewWorld, Preset, create_world};

struct World {
    dir: PathBuf,
    data: Arc<rc_data::VersionData>,
}

fn flat(tag: &str) -> World {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 version data missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-compare-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    (w.seed, w.preset, w.generate_structures) = (1, Preset::Flat, false);
    (w.game_mode, w.allow_commands) = (1, true);
    create_world(&dir, &data, &w).expect("world creation");
    World { dir, data }
}

/// Nothing spawns, falls from the sky or grows.
const STILL: &str = "
distance 3
gamerule minecraft:spawn_mobs false
gamerule minecraft:advance_weather false
gamerule minecraft:random_tick_speed 0
tp AgentS6 8 -40 8
load 0 0 1 0
";

impl World {
    fn play(&self, script: &str) -> Result<(String, u32), String> {
        play(&self.dir, &self.data, &[("before".into(), STILL.into()), ("scene".into(), script.into())])
    }

    fn record(&self, script: &str) -> String {
        self.play(script).expect("scene").0
    }
}

/// `TICK e KIND ...` of the entities of `kind`: tick and the fields after the kind.
fn entities<'a>(record: &'a str, kind: &'a str) -> impl Iterator<Item = (u32, Vec<&'a str>)> {
    record.lines().filter_map(move |l| {
        let mut w = l.split(' ');
        let tick = w.next()?.parse().ok()?;
        (w.next()? == "e" && w.next()? == kind).then(|| (tick, w.collect()))
    })
}

/// Everything which draws, at once, played twice with another scene between: the same bytes. The
/// chunks met on the way are generated during the scene.
#[test]
fn two_plays_give_the_same_record() {
    let w = flat("twice");
    let scene = "
region 0 -61 0 31 -56 15
gamerule minecraft:random_tick_speed 200
setblock 3 -60 3 minecraft:gravel
setblock 3 -55 3 minecraft:gravel
fill 5 -60 5 7 -59 7 minecraft:tnt
setblock 20 -60 5 minecraft:wheat
summon minecraft:cow 12.5 -60 12.5
summon minecraft:zombie 14.5 -60 3.5
summon minecraft:tnt 6.5 -58 6.5 {fuse:30}
tick 60
tp AgentS6 200 -40 8
tick 5
tp AgentS6 8 -40 8
tick 40
";
    let first = w.record(scene);
    assert!(entities(&first, "minecraft:item").count() > 0, "nothing dropped by the explosions");
    assert!(first.lines().any(|l| l.starts_with("10") && l.contains(" e minecraft:cow ")), "recorded to the end");
    w.record("region 0 -60 0 0 -60 0\nsummon minecraft:pig 4 -60 4\ntick 7\n");
    let again = w.record(scene);
    for (i, (a, b)) in first.lines().zip(again.lines()).enumerate() {
        assert_eq!(a, b, "line {}", i + 1);
    }
    assert_eq!(first.len(), again.len(), "one record longer than the other");
}

/// The entity's generator has started from this seed, whatever it drew since.
fn started_from(entity: &[&str], seed: i64) -> bool {
    let state = i64::from_str_radix(entity.last().expect("rng"), 16).expect("state");
    let mut r = JRand::new(seed);
    (0..100).any(|_| (r.state() == state, r.next_int()).0)
}

/// The next generator takes the seed asked for as it is, and the next entity its number, falling
/// blocks and items included: each takes one of both, as in the game.
#[test]
fn seeds_and_numbers_are_those_asked_for() {
    let w = flat("seeds");
    let record = w.record(
        "
region 0 -60 0 15 -50 15
seed 7
nextid 500
summon minecraft:arrow 4.5 -50 4.5
setblock 8 -55 8 minecraft:sand
settle 3
summon minecraft:item 10 -58 10 {Item:{id:\"minecraft:stick\"}}
summon minecraft:arrow 6.5 -50 6.5
tick 1
",
    );
    let of = |kind| entities(&record, kind).filter(|e| e.0 == 1).map(|e| e.1).collect::<Vec<_>>();
    let ids = |kind| of(kind).iter().map(|e| e[1].to_owned()).collect::<Vec<_>>();
    assert_eq!(ids("minecraft:arrow"), ["500", "503"]);
    assert_eq!(ids("minecraft:falling_block"), ["501"]);
    assert_eq!(ids("minecraft:item"), ["502"]);
    for (arrow, seed) in of("minecraft:arrow").iter().zip([7, 10]) {
        assert!(started_from(arrow, seed), "generator not started from {seed}");
    }
}

/// A mob takes as many seeds as in the game (counts read in records of the reference), so the mobs
/// created after it are those of the game.
#[test]
fn a_mob_takes_the_seeds_of_the_game() {
    let w = flat("mob-seeds");
    for (kind, seeds) in [("blaze", 1), ("goat", 2), ("frog", 4), ("warden", 4), ("piglin", 7)] {
        let record = w.record(&format!(
            "
region 0 -60 0 0 -60 0
seed 1000
summon minecraft:{kind} 4.5 -60 4.5 {{Rotation:[0f,0f]}}
summon minecraft:pig 12.5 -60 12.5 {{Rotation:[0f,0f]}}
tick 1
"
        ));
        let (_, pig) = entities(&record, "minecraft:pig").next().expect("pig");
        assert!(started_from(&pig, 1000 + seeds), "a {kind} takes {seeds} seeds");
    }
}

/// `random` reaches the draws of the blocks (fuse of a primer lit by an explosion: 10 to 29 ticks)
/// and of the levels' items, and `drawn` gives the generator back where it was.
#[test]
fn imposed_values_reach_the_level() {
    let w = flat("imposed");
    let fuse = |value: &str| {
        let record = w.record(&format!(
            "
region 0 -60 0 15 -55 15
setblock 8 -60 8 minecraft:tnt
random {value}
summon minecraft:tnt 7.5 -60 8.5 {{fuse:1}}
tick 40
"
        ));
        let ticks: Vec<u32> = entities(&record, "minecraft:tnt").map(|e| e.0).filter(|&t| t > 0).collect();
        ticks.len()
    };
    // The tick in which it is lit counts one, the one in which it explodes none.
    let (min, mid, max) = (fuse("min"), fuse("mid"), fuse("max"));
    assert_eq!((mid - min, max - min), (10, 19), "fuses 10, 20 and 29: {min} {mid} {max}");

    let popped = |words: &str| {
        w.record(&format!(
            "
region 0 -60 0 0 -60 0
{words}
setblock 4 -60 4 minecraft:stone
setblock 4 -60 4 minecraft:air destroy
tick 1
"
        ))
    };
    let drawn = popped("");
    assert_eq!(entities(&drawn, "minecraft:item").count(), 1);
    assert_eq!(popped("random max\nrandom drawn"), drawn);
    let (low, high) = (popped("random min"), popped("random max"));
    let at = |r: &str| entities(r, "minecraft:item").next().expect("item").1[3..].join(" ");
    assert!(at(&low) != at(&high) && at(&low) != at(&drawn), "position not imposed");
    let speed = |r: &str| at(r).split(' ').skip(4).take(3).collect::<Vec<_>>().join(" ");
    assert_eq!(speed(&low), speed(&high), "the speed of an item comes from its own generator");
}

/// The generators a level has here give one sequence, that of the game's generator from the seed `load`
/// gives: the spot where a block drops (items), then the angle of a primer (blocks).
#[test]
fn one_sequence_for_a_level() {
    let record = flat("shared").record(
        "
setblock 4 -60 4 minecraft:stone
setblock 4 -60 4 minecraft:air destroy
setblock 9 -60 9 minecraft:tnt
setblock 9 -60 10 minecraft:redstone_block
region 0 -60 0 0 -60 0
",
    );
    // The levels take their seeds by name: the overworld the first.
    let mut game = JRand::new(1);
    let mut near = || game.next_double() * 0.5 - 0.25;
    let spot = [4.5 + near(), -59.5 + near() - 0.125, 4.5 + near()];
    let turn = game.next_double() * f64::from(std::f32::consts::TAU);
    let read = |kind: &str, fields: std::ops::Range<usize>| -> Vec<f64> {
        let (_, words) = entities(&record, kind).next().expect(kind);
        words[fields].iter().map(|w| f64::from_bits(u64::from_str_radix(w, 16).expect("bits"))).collect()
    };
    assert_eq!(read("minecraft:item", 3..6), spot);
    assert_eq!(read("minecraft:tnt", 7..10), [-turn.sin() * 0.02, 0.2f32.into(), -turn.cos() * 0.02]);
}

/// A mistake in a scene is told with its line, not passed over.
#[test]
fn a_mistake_fails_the_scene() {
    let w = flat("mistakes");
    let region = "region 0 -60 0 0 -60 0\n";
    for (script, told) in [
        ("tick 1\n", "no `region`"),
        ("region 0 -60 0 0 -60\n", "line 1"),
        ("\n# note\nrandom low\n", "line 3"),
        ("tick\n", "line 1"),
        ("summon minecraft:no_such_animal\n", "cannot be read"),
        ("load 100 100 100 100\n", "does not tick"),
    ] {
        let script = if told.contains("region") || script.starts_with("region") {
            script.into()
        } else {
            format!("{script}{region}")
        };
        let e = w.play(&script).expect_err(told);
        assert!(e.contains(told), "{script}: {e}");
    }
    // A command which can be read but does nothing is part of the scene.
    assert_eq!(w.play(&format!("{region}kill @e[type=pig]\ntick 2\n")).expect("scene").1, 2);
}
