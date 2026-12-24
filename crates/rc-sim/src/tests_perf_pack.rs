//! The scene bench's `perf` data pack (`tools/bench/perf_pack.py`) compiles with our command
//! parser, the way the game compiles functions at load time: one invalid line makes the game
//! refuse the whole function, and the scene calling it then measures nothing. Needs the pack
//! written for the flat world (`python -I tools/bench/scenes.py pack-files target/perf-pack`)
//! and `RUSTCRAFT_PERF_PACK=<repo>/target/perf-pack/datapacks/perf`.

use std::collections::BTreeSet;

use crate::bench_kit;

fn pack_function_names(pack: &std::path::Path) -> BTreeSet<String> {
    let dir = pack.join("data").join("perf").join("function");
    std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".mcfunction").map(|n| format!("perf:{n}")))
        .collect()
}

#[test]
#[ignore = "needs RUSTCRAFT_PERF_PACK (tools/bench/scenes.py pack-files)"]
fn perf_pack_functions_compile() {
    let pack = bench_kit::perf_pack_dir();
    let names = pack_function_names(&pack);
    assert!(names.len() >= 50, "only {} functions in {}", names.len(), pack.display());
    let (p, dir) = bench_kit::flat_world_with_pack("perf-pack", &pack);
    let mut refused = Vec::new();
    for name in names.iter().filter(|n| !p.s.cmd.functions.contains_key(*n)) {
        // Refused at load: compiled again for the game's message.
        let file = pack.join("data/perf/function").join(format!("{}.mcfunction", &name["perf:".len()..]));
        let text = std::fs::read_to_string(&file).expect("function file");
        let lines: Vec<&str> = text.lines().collect();
        let why = match crate::commands::exec::compile_function(&lines, p.s.cmd.levels.get(2), &p.s.cmd.data) {
            Err(e) => e,
            Ok(_) => "refused at load".into(),
        };
        refused.push(format!("{name}: {why}"));
    }
    assert!(p.s.cmd.levels.len() > 2, "command tree missing: nothing was checked");
    assert_eq!(p.s.cmd.function_tags.get("minecraft:tick").map(|m| &m[..]), Some(&["perf:tick".to_owned()][..]));
    crate::tests_g3f13::finish(p, dir);
    assert!(refused.is_empty(), "{} functions refused:\n{}", refused.len(), refused.join("\n"));
}

/// The staging commands the scenes type in the chat (`pack-files` writes them in
/// `<out>/chat-commands`, next to the pack): the singleplayer host types them at level 4
/// (cheats on). A refused one shows an error in the chat and its scene measures an empty
/// view while nothing fails.
#[test]
#[ignore = "needs RUSTCRAFT_PERF_PACK (tools/bench/scenes.py pack-files)"]
fn scene_chat_commands_compile() {
    let pack = bench_kit::perf_pack_dir();
    let folder = pack.parent().and_then(std::path::Path::parent).expect("<out>/datapacks/perf").join("chat-commands");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("{}: {e} (run pack-files again)", folder.display()))
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    let (p, dir) = bench_kit::flat_world_with_pack("perf-chat-commands", &pack);
    assert!(p.s.cmd.levels.len() > 4, "command tree missing: nothing was checked");
    let (mut refused, mut checked) = (Vec::new(), 0);
    for file in &files {
        let text = std::fs::read_to_string(file).expect("commands file");
        for line in text.lines() {
            checked += 1;
            if let Err(e) = crate::commands::exec::compile_function(&[line], p.s.cmd.levels.get(4), &p.s.cmd.data) {
                refused.push(format!("{}: {line}: {e}", file.display()));
            }
        }
    }
    crate::tests_g3f13::finish(p, dir);
    assert!(checked >= 100, "only {checked} commands in {} files of {}", files.len(), folder.display());
    assert!(refused.is_empty(), "{} commands refused:\n{}", refused.len(), refused.join("\n"));
}

/// The room of the view `portal`, built by `prepare` on the official server for the scenes that
/// cross a portal (`prepare-portal-room.txt`, camera in the block (64, -60, 8)): run by our server,
/// its commands leave a whole lit portal six blocks in front of the camera. A frame one block off
/// would leave a fire there, and those scenes would measure a player standing in a closed room.
#[test]
#[ignore = "needs RUSTCRAFT_PERF_PACK (tools/bench/scenes.py pack-files)"]
fn prepare_portal_room_lights() {
    let pack = bench_kit::perf_pack_dir();
    let out = pack.parent().and_then(std::path::Path::parent).expect("<out>/datapacks/perf");
    let file = out.join("chat-commands").join("prepare-portal-room.txt");
    let commands =
        std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e} (run pack-files again)", file.display()));
    let (mut p, dir) = bench_kit::flat_world_with_pack("perf-portal-room", &pack);
    for line in commands.lines() {
        bench_kit::cmd(&mut p, line);
    }
    for x in 63..=64 {
        for y in -60..=-58 {
            bench_kit::cmd(&mut p, &format!("execute if block {x} {y} 14 minecraft:nether_portal[axis=x]"));
        }
    }
    bench_kit::cmd(&mut p, "execute if block 64 -60 8 minecraft:air");
    crate::tests_g3f13::finish(p, dir);
}

/// Two server scenes do the work they are named for (both measured nothing before): the
/// `items-merge-1` pile merges once landed (its items of a kind were all beyond the merge
/// reach), and every row of `redstone-dense` carries the clock's pulses to its last lamp (the
/// input dust and the comparator stood on air and broke; the comparator let no 2-tick pulse
/// through). Flat-world pads at (64, -61, 8) (`FLAT_SITES` of `scenes.py`).
#[test]
#[ignore = "needs RUSTCRAFT_PERF_PACK (tools/bench/scenes.py pack-files)"]
fn merge_pile_and_dense_circuit_work() {
    let pack = bench_kit::perf_pack_dir();
    let (mut p, dir) = bench_kit::flat_world_with_pack("perf-merge-pile", &pack);
    bench_kit::cmd(&mut p, "tp @a 64.5 -52 -13.5");
    bench_kit::function(&mut p, "perf:items_merge");
    let live = |p: &crate::blocks::probe::Probe| p.s.life.drops.iter().filter(|d| !d.is_removed()).count();
    assert_eq!(live(&p), 2000, "the pile was not dropped");
    // Landed after about 20 ticks; at rest an item looks for others every 40 ticks.
    bench_kit::run_ticks(&mut p, 45);
    let left = live(&p);
    crate::tests_g3f13::finish(p, dir);
    assert!(left < 1000, "{left} of 2,000 items left after landing: the pile did not merge");

    let (mut p, dir) = bench_kit::flat_world_with_pack("perf-dense-circuit", &pack);
    bench_kit::cmd(&mut p, "tp @a 64.5 -52 -13.5");
    bench_kit::cmd(&mut p, "scoreboard objectives add perf_lit dummy");
    bench_kit::function(&mut p, "perf:redstone_dense");
    for _ in 0..200 {
        bench_kit::run_ticks(&mut p, 1);
        for row in 0..15 {
            // Last lamp of the row, at (x + 23, y + 2, z - 21 + 3 row); unlit ticks fail the condition.
            let src = p.s.server_source();
            let z = 8 - 21 + 3 * row;
            let lit = format!(
                "execute if block 87 -59 {z} minecraft:redstone_lamp[lit=true] run scoreboard players add #row{row} perf_lit 1"
            );
            let _ = p.s.perform(src, &lit);
        }
    }
    let dark: Vec<i32> =
        (0..15).filter(|row| p.s.cmd.scores.get(&format!("#row{row}"), "perf_lit").unwrap_or(0) == 0).collect();
    crate::tests_g3f13::finish(p, dir);
    assert!(dark.is_empty(), "rows whose last lamp never lit in 200 ticks: {dark:?}");
}
