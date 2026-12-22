//! Command tests on the real tree (extractor): parsing, the game's errors.

use super::*;

/// The command trees of the version data; `None` (test skipped) only when the data is absent. Data
/// that is there with an incomplete tree is a failure, not a pass without assertions.
fn levels() -> Option<(Vec<Level>, rc_commands::Data)> {
    let data = rc_testdata::version_data()?;
    let path = rc_data::commands_path(&data.version);
    let lv = load_levels(&path);
    assert_eq!(lv.len(), 5, "command tree incomplete ({}): redo the data preparation", path.display());
    Some((lv, rc_commands::Data::from_version(&data)))
}

fn texts(c: &[Component]) -> Vec<String> {
    c.iter().map(|x| format!("{x:?}")).collect()
}

/// Durations round like the game, negative halves up: `-0.5t` is 0 ticks, `-1.5` is -1.
#[test]
fn time_ticks_rounds_negative_halves_up() {
    assert_eq!(cmds_basic::time_ticks("-0.5t"), 0);
    assert_eq!(cmds_basic::time_ticks("-0.5"), 0);
    assert_eq!(cmds_basic::time_ticks("-1.5"), -1);
    assert_eq!(cmds_basic::time_ticks("2.5"), 3);
    assert_eq!(cmds_basic::time_ticks("1.5d"), 36000);
}

#[test]
fn tree_per_level() {
    let Some((lv, _)) = levels() else { return };
    let names = |l: &Level| -> Vec<String> {
        let t = &l.tree;
        t.node(t.root).children.iter().map(|&c| t.node(c).name.clone()).collect()
    };
    // Without rights: commands of a non-operator in singleplayer (seed and version included).
    let n0 = names(&lv[0]);
    assert!(n0.contains(&"seed".to_owned()) && n0.contains(&"me".to_owned()) && !n0.contains(&"gamemode".to_owned()));
    // Owner: singleplayer commands, not those of the dedicated server.
    let n4 = names(&lv[4]);
    assert!(n4.contains(&"publish".to_owned()) && n4.contains(&"execute".to_owned()));
    assert!(!n4.contains(&"op".to_owned()) && !n4.contains(&"stop".to_owned()));
}

#[test]
fn parse_errors() {
    let Some((lv, data)) = levels() else { return };
    let l = &lv[4];
    // Unknown command: message then context "…<--[HERE]".
    let e = analyse(l, &data, "foo bar", 4).err().unwrap();
    assert_eq!(e.len(), 2);
    assert!(texts(&e)[0].contains("command.unknown.command"));
    assert!(texts(&e)[1].contains("command.context.here"));
    // Incomplete.
    let e = analyse(l, &data, "gamemode", 4).err().unwrap();
    assert!(texts(&e)[0].contains("command.unknown.command"));
    // Invalid argument.
    let e = analyse(l, &data, "gamemode foo", 4).err().unwrap();
    assert!(texts(&e)[0].contains("argument.gamemode.invalid"), "{:?}", texts(&e));
    // Valid, with redirected alias.
    let p = analyse(l, &data, "tp @s ~ ~1 ~", 4).ok().unwrap();
    assert_eq!(p.segs.len(), 2);
    assert_eq!(p.segs[0].path_str(), "tp");
    assert_eq!(p.segs[1].path_str(), "teleport <targets> <location>");
    let p = analyse(l, &data, "execute as @a at @s run say hi", 4).ok().unwrap();
    let paths: Vec<String> = p.segs.iter().map(|s| s.path_str().to_owned()).collect();
    assert_eq!(paths, ["execute as <targets>", "execute at <targets>", "execute run", "say <message>"]);
}

/// `test pos` and `test clearthat` run as another player of the list (`execute as <guest>`) look
/// through that player's eyes, not the installed player's. Before: `test pos` asked for a player
/// and `clearthat` failed. Fresh flat world, the 26.3 data cache and client jar required.
#[test]
fn test_commands_use_the_view_of_the_player_execute_as_names() {
    use crate::blocks::probe::{Probe, state_string};
    let (mut p, _dir) = crate::other_dimension_send_tests::new_world("test-view-guest");
    let (_packets, _keep) = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [1.5, -60.0, 0.5]);
    let run = |p: &mut Probe, c: &str| {
        let mut src = p.s.player_source();
        src.level = 4;
        p.s.perform(src, c)
    };
    // The test structure goes 3 blocks south of the host, its box on x 0..2, z 4..6.
    assert!(run(&mut p, "test create gt:made 3 2 3").0);
    let at = [0, -60, 3];
    assert_eq!(state_string(&p.s, p.s.get(at)), "minecraft:test_instance_block");
    // The guest faces south at the structure's floor; the host looks straight up.
    {
        let g = p.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_mut()).expect("guest in game");
        (g.yaw, g.pitch) = (0.0, 0.0);
    }
    p.s.pitch = -90.0;
    assert!(!run(&mut p, "test pos").0, "the host's own view sees no test");
    assert_eq!(run(&mut p, "execute as Guest run test pos"), (true, 1), "the guest's view");
    assert!(!run(&mut p, "test clearthat").0, "the host's own view sees no test");
    assert_eq!(state_string(&p.s, p.s.get(at)), "minecraft:test_instance_block");
    assert!(run(&mut p, "execute as Guest run test clearthat").0, "the guest's view");
    assert_eq!(state_string(&p.s, p.s.get(at)), "minecraft:air", "the structure the guest looks at");
    p.s.lan_close();
}
