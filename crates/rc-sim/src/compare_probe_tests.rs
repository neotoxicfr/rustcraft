//! The comparison probe itself (`compare_probe.rs`): the same record at every run, seeds and numbers
//! as asked, imposed values on every generator of a level, mistakes reported.

use std::path::PathBuf;
use std::sync::Arc;

use crate::blocks::JavaRandom;
use crate::compare_probe::{LevelRandom, play};
use crate::mobs::jrand::JRand;
use crate::newworld::{NewWorld, Preset, create_world};
use crate::rng::Rng;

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

/// Every entity takes its seed, whatever its number (19530 was read as the mark of a generator the
/// game has not).
#[test]
fn no_entity_number_is_taken_for_a_mark() {
    let record = flat("numbers").record(
        "
region 0 -60 0 0 -60 0
seed 1000
nextid 19530
summon minecraft:pig 4.5 -60 4.5
summon minecraft:pig 12.5 -60 12.5
tick 1
",
    );
    let pigs: Vec<_> = entities(&record, "minecraft:pig").map(|e| e.1).collect();
    assert!(started_from(&pigs[0], 1000) && started_from(&pigs[1], 1001), "{pigs:?}");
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

/// The numbers written in `fields` of an entity.
fn reals(entity: &[&str], fields: std::ops::Range<usize>) -> Vec<f64> {
    entity[fields].iter().map(|w| f64::from_bits(u64::from_str_radix(w, 16).expect("bits"))).collect()
}

/// The spot where a block broken at `p` drops, drawn from its level's generator.
fn spot(level: &mut JRand, p: [i32; 3]) -> Vec<f64> {
    let mut near = |c: i32, low: f64| f64::from(c) + 0.5 + (level.next_double() * 0.5 - 0.25) - low;
    vec![near(p[0], 0.0), near(p[1], 0.125), near(p[2], 0.0)]
}

/// The conditions a command reads (`execute if predicate`) draw from their level's
/// generator, as in the game: an imposed value decides them, and a drawn one is taken from the level.
#[test]
fn conditions_of_commands_draw_from_the_level() {
    let w = flat("conditions");
    let half = "{type:\"minecraft:random_chance\",chance:0.5}";
    for (value, met) in [("min", true), ("max", false)] {
        let record = w.record(&format!(
            "
region 0 -60 0 15 -60 15
random {value}
execute if predicate {half} run setblock 4 -60 4 minecraft:stone
execute if predicate {half} run setblock 8 -60 8 minecraft:stone
tick 1
"
        ));
        let stones = record.lines().filter(|l| l.ends_with(" minecraft:stone")).count();
        assert_eq!(stones, if met { 2 } else { 0 }, "random {value}");
    }
    let record = w.record(&format!(
        "
setblock 4 -60 4 minecraft:stone
execute if predicate {half} run gamerule minecraft:random_tick_speed 0
setblock 4 -60 4 minecraft:air destroy
region 0 -60 0 0 -60 0
"
    ));
    let mut game = JRand::new(1);
    game.next_float();
    let (_, item) = entities(&record, "minecraft:item").next().expect("item");
    assert_eq!(reals(&item, 3..6), spot(&mut game, [4, -60, 4]), "the condition takes one draw");
}

/// What a command does in another dimension draws from the generator of that dimension, and leaves
/// that of the player's where it was.
#[test]
fn a_command_elsewhere_draws_from_the_level_it_works_in() {
    let record = flat("elsewhere").record(
        "
execute in minecraft:the_nether run forceload add 0 0
settle 5
load 0 0 1 0
execute in minecraft:the_nether run setblock 4 100 4 minecraft:stone
execute in minecraft:the_nether run setblock 4 100 4 minecraft:air destroy
setblock 4 -60 4 minecraft:stone
setblock 4 -60 4 minecraft:air destroy
region 0 -60 0 0 -60 0
execute in minecraft:the_nether run tp AgentS6 8 100 8
region 0 100 0 0 100 0
",
    );
    let items: Vec<_> = entities(&record, "minecraft:item").map(|e| reals(&e.1, 3..6)).collect();
    // The levels take their seeds by name: overworld, end, nether.
    let want = [spot(&mut JRand::new(1), [4, -60, 4]), spot(&mut JRand::new(3), [4, 100, 4])];
    assert_eq!(items, want);
}

/// The blocks a wind burst reaches are triggered in the order of the game: that of its hash table,
/// which the highest values leave as it is when they shuffle it. A lit lever met before the door it
/// holds open closes it, and the burst opens it again; met after, it leaves it closed.
#[test]
fn a_wind_burst_triggers_blocks_in_the_order_of_the_game() {
    // Lever, then the lower half of its door; the burst is at 8 -60 8.
    let pairs = [
        ([5, -60, 8], [6, -60, 8]),
        ([11, -60, 8], [10, -60, 8]),
        ([8, -60, 5], [8, -60, 6]),
        ([8, -60, 11], [8, -60, 10]),
        ([5, -60, 5], [5, -60, 6]),
        ([11, -60, 11], [11, -60, 10]),
        ([5, -60, 11], [6, -60, 11]),
        ([11, -60, 5], [10, -60, 5]),
    ];
    let mut scene = String::from("region 0 -60 0 15 -60 15\nrandom max\n");
    for ([lx, ly, lz], [x, y, z]) in pairs {
        scene += &format!(
            "setblock {x} {y} {z} minecraft:oak_door[half=lower,open=true,powered=true] strict
setblock {x} {} {z} minecraft:oak_door[half=upper,open=true,powered=true] strict
setblock {lx} {ly} {lz} minecraft:lever[face=floor,powered=true] strict\n",
            y + 1
        );
    }
    scene += "summon minecraft:breeze_wind_charge 8.5 -59 8.5 {Motion:[0d,-1d,0d]}\ntick 3\n";
    let record = flat("burst").record(&scene);
    let last = |[x, y, z]: [i32; 3]| {
        let place = format!(" b {x} {y} {z} ");
        record.lines().rfind(|l| l.contains(&place)).expect("block recorded").to_owned()
    };
    // The burst reaches between 385 and 768 blocks: a table of 1024.
    let slot = |[x, y, z]: [i32; 3]| {
        let h = (z.wrapping_mul(31).wrapping_add(y)).wrapping_mul(31).wrapping_add(x) as u32;
        (h ^ h >> 16) & 1023
    };
    let mut seen = [0; 2];
    for (lever, door) in pairs {
        assert!(last(lever).contains("powered=false"), "lever not reached: {}", last(lever));
        let open = slot(lever) < slot(door);
        seen[usize::from(open)] += 1;
        assert!(last(door).contains(&format!("open={open}")), "lever {lever:?}: {}", last(door));
    }
    assert!(seen[0] > 0 && seen[1] > 0, "both orders: {seen:?}");
}

/// `/spreadplayers` takes one seed of the counter for the generator which places its targets, and
/// `/playsound` one long of its level.
#[test]
fn commands_with_draws_of_their_own() {
    let record = flat("commands").record(
        "
region 0 -60 0 0 -60 0
seed 100
summon minecraft:arrow 4.5 -50 4.5
spreadplayers 8 8 1 6 false @e[type=arrow]
playsound minecraft:block.bell.use master @a
setblock 4 -60 4 minecraft:stone
setblock 4 -60 4 minecraft:air destroy
summon minecraft:arrow 8.5 -50 8.5
region 0 -60 0 0 -60 0
",
    );
    let arrows: Vec<_> = entities(&record, "minecraft:arrow").map(|e| e.1).collect();
    // Around 8.5 8.5, the middle of the block given.
    let mut place = JRand::new(101);
    let mut at = || (8.5 - 6.0 + place.next_double() * 12.0).floor() + 0.5;
    let (x, z) = (at(), at());
    let spread = reals(&arrows[0], 3..6);
    assert_eq!([spread[0], spread[2]], [x, z]);
    // The item takes the seed before.
    assert!(started_from(&arrows[1], 103), "one seed for the command");
    let mut game = JRand::new(1);
    game.next_long();
    let (_, item) = entities(&record, "minecraft:item").next().expect("item");
    assert_eq!(reals(&item, 3..6), spot(&mut game, [4, -60, 4]), "one long for the sound");
}

/// Seeds taken from the counter between `seed 100`, where `scene` says `SEED`, and its end: read in the
/// generator of a pig created last.
fn seeds_taken(w: &World, scene: &str) -> i64 {
    let record = w.record(&format!(
        "
region 0 -60 0 0 -60 0
{}
kill @e[type=pig]
summon minecraft:pig 12.5 -60 12.5 {{Rotation:[0f,0f]}}
tick 1
",
        scene.replace("SEED", "seed 100")
    ));
    let (_, pig) = entities(&record, "minecraft:pig").next().expect("pig");
    (0..50).find(|n| started_from_exactly(&pig, 100 + n)).expect("seed of the pig")
}

/// The entity's generator has started from this seed and drawn little: its identifier, its first tick.
fn started_from_exactly(entity: &[&str], seed: i64) -> bool {
    let state = i64::from_str_radix(entity.last().expect("rng"), 16).expect("state");
    let mut r = JRand::new(seed);
    (0..20).any(|_| (r.state() == state, r.next_int()).0)
}

/// What the game draws from its clock or shuffles without a generator takes no seed: a template placed
/// without a seed (two generators below full integrity), the cells around a villager kept in at night.
#[test]
fn the_clock_and_the_shuffles_take_no_seed() {
    let w = flat("no-seed");
    let saved = "
setblock 4 -60 5 minecraft:stone
setblock 4 -60 4 minecraft:structure_block[mode=save]{mode:\"SAVE\",name:\"minecraft:one\",posX:0,posY:0,posZ:1,sizeX:1,sizeY:1,sizeZ:1}
setblock 4 -60 3 minecraft:redstone_block
settle 2
SEED
place template minecraft:one 8 -60 8 none none ";
    for integrity in ["1.0", "0.5"] {
        assert_eq!(seeds_taken(&w, &format!("{saved}{integrity} 0")), 0, "integrity {integrity}");
    }
    let placed = w.record(&format!("region 8 -60 8 8 -60 8\n{}1.0 0\ntick 1\n", saved.replace("SEED", "")));
    assert!(placed.ends_with("minecraft:stone\n"), "nothing placed: {placed}");

    let villager = "
gamerule minecraft:advance_time false
time set 14000
fill 1 -60 1 8 -56 8 minecraft:stone hollow
summon minecraft:villager 4.5 -59 4.5
settle 1
SEED
settle 300";
    assert_eq!(seeds_taken(&w, villager), 0, "a villager shut in");
}

/// An entity which is not summoned takes its seed too: an armour stand put by a dispenser, the knot made
/// again for an animal tied to a fence. So does one summoned with its identifier.
#[test]
fn every_entity_created_takes_its_seed() {
    let w = flat("one-each");
    let dispensed = "
setblock 4 -60 4 minecraft:dispenser[facing=up]{Items:[{Slot:0b,id:\"minecraft:armor_stand\",count:1}]}
SEED
setblock 4 -60 3 minecraft:redstone_block
settle 6";
    assert_eq!(seeds_taken(&w, dispensed), 1, "armour stand");
    let tied = "
setblock 4 -60 4 minecraft:oak_fence
SEED
summon minecraft:cow 6.5 -60 4.5 {leash:[I;4,-60,4]}
settle 2";
    assert_eq!(seeds_taken(&w, tied), 2, "cow and knot");
    for kind in ["end_crystal", "evoker_fangs", "armor_stand", "arrow"] {
        for uuid in ["", "{UUID:[I;1,2,3,4]}"] {
            let summoned = format!("SEED\nsummon minecraft:{kind} 4.5 -60 4.5 {uuid}");
            assert_eq!(seeds_taken(&w, &summoned), 1, "{kind} {uuid}");
        }
    }
}

/// With `block_drops` off, the spot where a block would drop is drawn all the same.
#[test]
fn a_drop_refused_by_the_rule_is_drawn() {
    let record = flat("no-drop").record(
        "
setblock 4 -60 4 minecraft:stone
setblock 6 -60 4 minecraft:stone
gamerule minecraft:block_drops false
setblock 4 -60 4 minecraft:air destroy
gamerule minecraft:block_drops true
setblock 6 -60 4 minecraft:air destroy
region 0 -60 0 0 -60 0
",
    );
    let mut game = JRand::new(1);
    spot(&mut game, [4, -60, 4]);
    let items: Vec<_> = entities(&record, "minecraft:item").map(|e| reals(&e.1, 3..6)).collect();
    assert_eq!(items, [spot(&mut game, [6, -60, 4])]);

    // Those of an explosion too: the next block drops at the same spot, whatever the rule was.
    let after_a_blast = |rule: bool| {
        let record = flat("no-blast-drop").record(&format!(
            "
gamerule minecraft:block_drops {rule}
summon minecraft:tnt 4.5 -60 4.5 {{fuse:1}}
settle 3
gamerule minecraft:block_drops true
kill @e[type=item]
setblock 12 -60 12 minecraft:stone
setblock 12 -60 12 minecraft:air destroy
region 0 -60 0 0 -60 0
"
        ));
        let items: Vec<_> = entities(&record, "minecraft:item").map(|e| reals(&e.1, 3..6)).collect();
        assert_eq!(items.len(), 1);
        items
    };
    assert_eq!(after_a_blast(false), after_a_blast(true));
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
        ("watch pig\n", "player expected"),
        ("client jump\n", "not something a client does here"),
        ("client move 1 2 ground\n", "not something a client does here"),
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

/// What a client sends, and the line of the player: a fall of 4 blocks, a loaf eaten, a death and the
/// way back (`test_reference.py` asks the same of the game).
#[test]
fn the_player_does_what_its_client_says() {
    let w = flat("client");
    let record = w.record(
        "gamerule minecraft:send_command_feedback false
gamerule minecraft:respawn_radius 0
tp AgentS6 8.5 -56 8.5
gamemode survival AgentS6
load 0 0 1 0
watch player
region 0 -60 0 0 -60 0
tick 1
client move 8.5 -58 8.5 air
tick 1
client move 8.5 -60 8.5 ground
client look 90 45
tick 1
give AgentS6 bread
effect give AgentS6 minecraft:hunger 1 255
tick 20
client use main
tick 33
kill AgentS6
tick 1
client respawn
tick 2
",
    );
    let lines: Vec<Vec<&str>> =
        record.lines().map(|l| l.split(' ').collect()).filter(|w: &Vec<&str>| w[1] == "p").collect();
    let field = |tick: usize, name: &str| {
        let w = &lines[tick];
        assert_eq!(w[0], tick.to_string());
        w[2..].chunks(2).find(|f| f[0] == name).expect("a field of the line")[1]
    };
    let life = |tick| f32::from_bits(u32::from_str_radix(field(tick, "health"), 16).expect("bits"));
    assert_eq!([0, 1, 2, 3].map(life), [20.0, 20.0, 20.0, 19.0]);
    assert_eq!(["yaw", "pitch", "ground"].map(|n| field(3, n)), ["42b40000", "42340000", "true"]);
    assert_eq!([23, 24, 56].map(|t| field(t, "using")), ["0", "31", "0"]);
    assert!(field(23, "items").contains("0=minecraft:bread*1~0"));
    assert_eq!(field(56, "items"), "none");
    let said = field(57, "said");
    assert_eq!(said, "died:death.attack.genericKill(AgentS6)|chat:death.attack.genericKill(AgentS6)");
    assert_eq!([57, 58, 59].map(life), [0.0, 20.0, 20.0]);
}

/// The generators take the room and the text they have in the program delivered, a mark only shows in
/// the state: recorded sizes and fingerprints of whole mobs hold them.
#[test]
fn the_probe_leaves_no_trace_in_a_generator() {
    assert_eq!([size_of::<JRand>(), size_of::<JavaRandom>()], [24, 8]);
    let texts = || {
        let (mob, block, item) = (JRand::new(1), JavaRandom::new(1), Rng::new(1));
        assert!(mob.level().is_none() && block.level().is_none() && item.level().is_none());
        format!("{mob:?} {block:?} {item:?}")
    };
    assert!(!texts().contains("level"), "{}", texts());

    for level in [LevelRandom::marked(1 << 48), LevelRandom::marked(5 << 48)] {
        assert!(level.is_some());
        // Every bit of the state set: none is read as a mark, none is lost.
        for seed in [0, -1, 0x5_DEEC_E66D, !0x5_DEEC_E66D] {
            let (mut mob, mut block) = (JRand::new(seed), JavaRandom::new(seed));
            let before = format!("{mob:?} {block:?}");
            mob.follow(level);
            block.follow(level);
            assert_eq!([mob.level(), block.level()], [level; 2]);
            mob.follow(None);
            block.follow(None);
            assert_eq!([mob.level(), block.level()], [None; 2]);
            assert_eq!(format!("{mob:?} {block:?}"), before);
        }
    }
}

/// An empty stack thrown at random draws nothing: the game stops before it creates the item.
#[test]
fn an_empty_stack_draws_nothing() {
    let (mut p, _dir) = crate::other_dimension_send_tests::new_world("empty-stack");
    let (drawn, items) = (p.s.life.rng, p.s.life.drops.len());
    let mut throw = |count| {
        let stack = crate::player::Stack { id: "minecraft:stone".into(), count, components: None };
        p.s.spawn_item_random([0.5, -50.0, 0.5], stack, 10);
        (p.s.life.rng == drawn, p.s.life.drops.len() - items)
    };
    assert_eq!(throw(0), (true, 0));
    assert_eq!(throw(1), (false, 1));
}
