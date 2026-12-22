//! Entity and message arguments read like the game's: an argument that takes players only keeps
//! the players found, and a message ends a selector where the selector reader stops. Fresh flat
//! world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use crate::commands::cmds_ents::plain;
use crate::other_dimension_send_tests::{new_world, run};

/// `@s` naming a mob in an argument that takes players only finds no player: `give` and
/// `experience query` fail. Before: `give` succeeded without giving anything, and `experience
/// query` read the host's experience. A selector that finds the player still works.
#[test]
fn a_players_only_argument_finds_no_player_in_a_mob() {
    let (mut p, _dir) = new_world("players-only");
    run(&mut p, "summon minecraft:pig 3 -60 3 {NoAI:1b,PersistenceRequired:1b}");
    for text in [
        "execute as @e[type=minecraft:pig,limit=1] run give @s minecraft:stone",
        "execute as @e[type=minecraft:pig,limit=1] run experience query @s points",
    ] {
        let src = p.s.server_source();
        let (done, _) = p.s.perform(src, text);
        assert!(!done, "accepted: {text}");
    }
    run(&mut p, "give @a minecraft:stone");
    run(&mut p, "execute as @a run experience query @s points");
}

/// A bracket inside a quoted option value is text of the value: `@e[name="A[B"] fin` keeps its
/// ` fin`. Before: the bracket was counted and the selector ran to the end of the message. The
/// selectors around still name what they find.
#[test]
fn a_message_selector_ends_where_the_selector_reader_stops() {
    let (mut p, _dir) = new_world("message-selector");
    run(&mut p, "summon minecraft:pig 3 -60 3 {NoAI:1b,PersistenceRequired:1b,CustomName:\"Bob\"}");
    let src = p.s.server_source();
    let quoted = p.s.arg_message(&src, "@e[name=\"A[B\"] fin");
    assert_eq!(plain(&quoted), " fin");
    let named = p.s.arg_message(&src, "@e[type=minecraft:pig] says @e[name='x]'] hi");
    assert_eq!(plain(&named), "Bob says  hi");
}
