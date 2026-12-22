//! A command block's command runs like any top-level command, and its output stays with the
//! block whatever world the command runs in. Fresh flat world: the 26.3 data cache and the client
//! jar are required (absent: FAILURE).

use crate::blocks::probe::Probe;
use crate::dims::NETHER;
use crate::other_dimension_send_tests::{new_world, run, value_of};

fn ticks(p: &mut Probe, n: usize) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// Places an impulse command block at `at` that runs `command` on its own, and lets it run.
fn run_block(p: &mut Probe, at: [i32; 3], command: &str) {
    let [x, y, z] = at;
    run(p, &format!("setblock {x} {y} {z} minecraft:command_block{{auto:1b,Command:\"{command}\"}}"));
    ticks(p, 2);
}

fn scored(p: &mut Probe) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, "scoreboard players get #n o").0
}

/// A command block of the overworld running `execute in minecraft:the_nether run …` keeps the
/// command's output; the command block standing at the same place in the Nether keeps nothing.
/// Before: the output went to the Nether's block (or was lost without one).
#[test]
fn a_command_block_keeps_the_output_of_a_command_run_in_another_world() {
    let (mut p, _dir) = new_world("block-output-world");
    run(&mut p, "execute in minecraft:the_nether run forceload add 0 0");
    p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
    run(&mut p, "scoreboard objectives add o dummy");
    let at = [1, 70, 1];
    run(&mut p, "execute in minecraft:the_nether run setblock 1 70 1 minecraft:command_block");
    run_block(&mut p, at, "execute in minecraft:the_nether run scoreboard players set #n o 1");
    assert_eq!(value_of(&mut p, "scoreboard players get #n o"), 1, "the command ran");
    let here = p.s.be_get(at).and_then(|b| b.get("LastOutput")).map(|o| format!("{o:?}"));
    assert!(here.as_deref().is_some_and(|o| o.contains("commands.scoreboard.players.set")), "kept output: {here:?}");
    let there = p.s.in_world(NETHER, |s| s.be_get(at).map(|b| b.get("LastOutput").is_some()));
    assert_eq!(there, Some(false), "the Nether's block keeps no output");
}

/// A command block's command opens an execution context of its own, as typed in the chat: with
/// `max_command_sequence_length` at 2, a command of eleven steps stops before its end. Before: the
/// block ran it whole. With the limit raised, the same block command runs to its end.
#[test]
fn a_command_block_counts_its_command_against_the_quota() {
    let (mut p, _dir) = new_world("block-quota");
    run(&mut p, "scoreboard objectives add o dummy");
    run(&mut p, "gamerule max_command_sequence_length 2");
    let long = format!("execute{} run scoreboard players set #n o 1", " positioned 0 0 0".repeat(10));
    let src = p.s.server_source();
    let _ = p.s.perform(src, &long);
    assert!(!scored(&mut p), "typed: stopped by the quota");
    run_block(&mut p, [1, 70, 1], &long);
    assert!(!scored(&mut p), "run by a command block: stopped by the quota too");
    run(&mut p, "gamerule max_command_sequence_length 65536");
    run_block(&mut p, [3, 70, 1], &long);
    assert!(scored(&mut p), "the limit raised: the block's command runs to its end");
}
