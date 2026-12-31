//! Rules of the commands of 26.4, on a fresh flat world: the loot definitions a command holds
//! (their form, then what they read), effects by tag, coordinates `^ ^`, names checked when they
//! are read, test patterns looked up when the command runs, answers to the suggestions.

use std::path::PathBuf;

use crate::blocks::probe::Probe;
use crate::other_dimension_send_tests::new_world;

const MCMETA: &str = r#"{"pack":{"description":"r","pack_format":129,"min_format":129,"max_format":129}}"#;

/// The new world opened again with a pack of these files (path under `data/`, content).
fn with_pack(tag: &str, files: &[(&str, &str)]) -> (Probe, PathBuf) {
    let (p, dir) = crate::tests_g3f13::open(tag);
    let data = p.s.data.clone();
    drop(p);
    let pack = dir.join("datapacks").join("r");
    let write = |rel: &str, body: &str| {
        let file = pack.join(rel);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("pack folder");
        std::fs::write(file, body).expect("pack file");
    };
    write("pack.mcmeta", MCMETA);
    for (name, body) in files {
        write(&format!("data/{name}"), body);
    }
    (crate::tests_g3f13::reopen(&dir, data), dir)
}

/// The command run by an operator: (success, value, what the player was sent).
fn operator(p: &mut Probe, c: &str) -> (bool, i32, String) {
    let _ = p.take_events();
    let mut src = p.s.player_source();
    src.level = 4;
    let (ok, v) = p.s.perform(src, c);
    let chat: Vec<String> = p.take_events().iter().map(|e| format!("{e:?}")).collect();
    (ok, v, chat.join("\n"))
}

fn refused(p: &mut Probe, c: &str, key: &str) {
    let (ok, _, chat) = operator(p, c);
    assert!(!ok && chat.contains(key), "{c}: {key} expected, got {ok} {chat}");
}

fn value(p: &mut Probe, c: &str) -> i32 {
    let (ok, v, chat) = operator(p, c);
    assert!(ok, "refused: {c}: {chat}");
    v
}

fn suggested(p: &mut Probe, text: &str) -> Vec<String> {
    p.s.compute_suggestions(text, 4).list.into_iter().map(|s| s.text).collect()
}

const FORM: &str = "argument.resource_or_id.failed_to_parse";
const PLACE: &str = "argument.resource.validation_failed";

/// A condition that reads the attacker, which no command gives.
const READS_THE_ATTACKER: &str =
    r#"{type:"int_value_check",value:{type:"score",target:{type:"context",target:"attacker"},score:"x"},test:1}"#;

/// Every definition written in a command is read whole with it. Before: taken as it was, and the
/// command did nothing, or something else.
#[test]
fn a_definition_written_in_a_command_is_read_with_it() {
    let (mut p, dir) = new_world("rules-form");
    for text in [
        r#"loot give @s loot {pools:[{rolls:1,entries:[{type:"nope"}]}]}"#,
        r#"loot give @s loot {pools:[{rolls:1,entries:"x"}]}"#,
        r#"execute if predicate {type:"nope"}"#,
        r#"execute if predicate {type:"random_chance",chance:"x"}"#,
        r#"item modify entity @s weapon.mainhand {type:"nope"}"#,
        r#"item modify entity @s weapon.mainhand {type:"set_count",count:{type:"nope"}}"#,
    ] {
        refused(&mut p, text, FORM);
    }
    // Numbers and booleans in any of their forms.
    for text in [
        r#"execute if predicate {type:"random_chance",chance:1}"#,
        r#"execute if predicate {type:"random_chance",chance:1.0d}"#,
        r#"execute if predicate {type:"entity_properties",entity:"this",predicate:{flags:{is_sneaking:false}}}"#,
        r#"execute if predicate {type:"entity_properties",entity:"this",predicate:{flags:{is_sneaking:0b}}}"#,
    ] {
        assert_eq!(value(&mut p, text), 1, "{text}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// What a definition reads must exist where the command uses it, written in place or named: a
/// block's table wants the tool, that `loot … loot` has not. A condition that asks for a missing
/// thing by itself is no fault: it is never met.
#[test]
fn a_definition_reads_only_what_the_command_has() {
    let (mut p, dir) = new_world("rules-place");
    refused(&mut p, "loot give @s loot minecraft:blocks/coal_ore", PLACE);
    refused(&mut p, &format!("execute if predicate {READS_THE_ATTACKER}"), PLACE);
    refused(&mut p, r#"loot give @s loot {pools:[],modifier:{type:"copy_name",source:"attacker"}}"#, PLACE);
    refused(&mut p, r#"execute if predicate {type:"match_tool"}"#, "commands.execute.conditional.fail");
    let (ok, ..) = operator(&mut p, "loot give @s loot minecraft:chests/simple_dungeon");
    assert!(ok);
    crate::tests_g3f13::finish(p, dir);
}

/// A function holding a wrong definition is not loaded, whichever way it is wrong; a macro is
/// refused when it runs, with its own message.
#[test]
fn functions_with_a_wrong_definition_are_refused() {
    let misplaced = format!("execute if predicate {READS_THE_ATTACKER} run seed");
    let macro_line = format!("$say $(x)\n$execute if predicate {} run seed\n", READS_THE_ATTACKER.replace("attacker", "$(who)"));
    let files = [
        ("r/function/form.mcfunction", "execute if predicate {type:\"nope\"} run seed\n"),
        ("r/function/place.mcfunction", misplaced.as_str()),
        ("r/function/good.mcfunction", "execute if predicate {type:\"random_chance\",chance:1} run seed\n"),
        ("r/function/late.mcfunction", macro_line.as_str()),
    ];
    let (mut p, dir) = with_pack("rules-functions", &files);
    for (name, loaded) in [("form", false), ("place", false), ("good", true), ("late", true)] {
        assert_eq!(p.s.cmd.functions.contains_key(&format!("r:{name}")), loaded, "{name}");
    }
    refused(&mut p, r#"function r:late {x:1,who:"attacker"}"#, "commands.function.error.validation");
    refused(&mut p, r#"function r:late {x:1,who:"attacker"}"#, "Failed to validate function 'r:late': ");
    refused(&mut p, r#"function r:late {x:1,who:"nope"}"#, "commands.function.error.parse");
    let (.., chat) = operator(&mut p, r#"function r:late {x:1,who:"this"}"#);
    assert!(!chat.contains("commands.function.error"), "{chat}");
    crate::tests_g3f13::finish(p, dir);
}

/// The first wrong line of a function is the one told, and a line has a length the game bears.
#[test]
fn the_first_wrong_line_is_told() {
    let (p, dir) = new_world("rules-lines");
    let lvl = p.s.cmd.level(2);
    let misplaced = &format!("execute if predicate {READS_THE_ATTACKER} run seed");
    let compile = |lines: &[&str]| super::functions::compile_function(lines, lvl, &p.s.cmd.data).err();
    let told = compile(&["seed", misplaced, "nothing"]).expect("refused");
    assert!(told.starts_with("Command on line 2 is not valid"), "{told}");
    let told = compile(&["nothing", misplaced]).expect("refused");
    assert!(told.starts_with("Whilst parsing command on line 1"), "{told}");
    let long = |units: usize| format!("tag @s add {}", "a".repeat(units - 11));
    assert_eq!(compile(&[&long(2_000_000)]), None);
    let told = compile(&[&long(2_000_001)]).expect("refused");
    assert!(told.starts_with("Command too long: 2000001 characters, contents: tag @s add aaa"), "{}", &told[..80]);
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

/// `effect` takes a tag: every effect of it, counted together; an empty one is refused.
#[test]
fn effects_are_given_and_cleared_by_tag() {
    let files = [
        ("r/tags/mob_effect/two.json", r#"{"values":["minecraft:speed","minecraft:haste"]}"#),
        ("r/tags/mob_effect/none.json", r#"{"values":[]}"#),
    ];
    let (mut p, dir) = with_pack("rules-effects", &files);
    assert_eq!(value(&mut p, "effect give @s #r:two 100"), 2);
    let (ok, _, chat) = operator(&mut p, "effect give @s #r:two 100");
    assert!(!ok && chat.contains("commands.effect.give.failed.single"), "{chat}");
    assert_eq!(value(&mut p, "effect clear @s minecraft:speed"), 1);
    let (ok, v, chat) = operator(&mut p, "effect clear @s #r:two");
    assert!(ok && v == 1 && chat.contains("commands.effect.clear.specific.success.single"), "{v} {chat}");
    refused(&mut p, "effect clear @s #r:two", "commands.effect.clear.specific.failed.single");
    refused(&mut p, "effect give @s #r:none 5", "commands.effect.no_effects");
    refused(&mut p, "effect give @s #r:missing 5", "argument.resource_tag.not_found");
    crate::tests_g3f13::finish(p, dir);
}

/// Tags of predicates and of item modifiers written in definitions, or as the definition itself.
/// Before: always empty, and a tag of modifiers as a definition changed nothing.
#[test]
fn definitions_name_tags_of_predicates_and_modifiers() {
    let files = [
        ("r/predicate/yes.json", r#"{"type":"minecraft:random_chance","chance":1}"#),
        ("r/predicate/no.json", r#"{"type":"minecraft:random_chance","chance":0}"#),
        ("r/tags/predicate/good.json", r#"{"values":["r:yes"]}"#),
        ("r/tags/predicate/mixed.json", r#"{"values":["r:yes","r:no"]}"#),
        ("r/item_modifier/three.json", r#"{"type":"minecraft:set_count","count":3}"#),
        ("r/item_modifier/two_more.json", r#"{"type":"minecraft:set_count","count":2,"add":true}"#),
        ("r/tags/item_modifier/five.json", r#"{"values":["r:three","r:two_more"]}"#),
    ];
    let (mut p, dir) = with_pack("rules-tags", &files);
    assert_eq!(value(&mut p, r##"execute if predicate {type:"all_of",terms:"#r:good"}"##), 1);
    assert!(!operator(&mut p, r##"execute if predicate {type:"all_of",terms:"#r:mixed"}"##).0);
    assert_eq!(value(&mut p, r##"execute if predicate {type:"any_of",terms:"#r:mixed"}"##), 1);
    // In the order of the tag: three, then two more.
    let hand = 36 + p.s.held as usize;
    for modifier in [r##""#r:five""##, r##"{type:"sequence",functions:"#r:five"}"##] {
        value(&mut p, "item replace entity @s weapon.mainhand with minecraft:stone 1");
        value(&mut p, &format!("item modify entity @s weapon.mainhand {modifier}"));
        assert_eq!(p.s.slots[hand].as_ref().map(|s| s.count), Some(5), "{modifier}");
    }
    let entry = r#"{type:"item",name:"stone"}"#;
    for table in [
        format!(r##"{{pools:[{{rolls:1,entries:[{entry}]}}],modifier:"#r:five"}}"##),
        format!(r##"{{pools:[{{rolls:1,entries:[{entry}],modifier:"#r:five"}}]}}"##),
        r##"{pools:[{rolls:1,entries:[{type:"item",name:"stone",modifier:"#r:five"}]}]}"##.to_owned(),
    ] {
        value(&mut p, "item replace entity @s weapon.mainhand with minecraft:air");
        value(&mut p, &format!("loot replace entity @s weapon.mainhand loot {table}"));
        assert_eq!(p.s.slots[hand].as_ref().map(|s| s.count), Some(5), "{table}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// A provider that does not read as an identifier is a value: `+5` is a number, `5` the element
/// `minecraft:5`. Before: `+5` was read, then refused as an unknown element.
#[test]
fn a_signed_number_is_a_provider() {
    let (mut p, dir) = new_world("rules-signed");
    assert_eq!(value(&mut p, "compute default integer +5"), 5);
    assert!(operator(&mut p, "compute default float +2.5").0);
    refused(&mut p, "compute default integer 5", "argument.resource_or_id.no_such_element");
    crate::tests_g3f13::finish(p, dir);
}

/// `^left ^forward` on the ground plane: along the yaw alone, whatever the pitch. Before: refused.
#[test]
fn local_coordinates_on_the_ground_plane_follow_the_yaw() {
    let (mut p, dir) = new_world("rules-local");
    let from = "execute positioned 10.0 70 20.0 rotated 90 45 run";
    // Facing west: 5 forward is 5 less in X, 3 to the left is 3 more in Z.
    assert!(operator(&mut p, &format!("{from} worldborder center ^3 ^5")).0);
    let [x, z] = p.s.cmd.border.center;
    assert!((x - 5.0).abs() < 1e-3 && (z - 23.0).abs() < 1e-3, "{x} {z}");
    refused(&mut p, "worldborder center ^3 5", "argument.pos.mixed");
    refused(&mut p, "worldborder center ^3", "argument.pos2d.incomplete");
    crate::tests_g3f13::finish(p, dir);
}

/// A name nobody bears is refused when the command is read, with the message of its argument; a
/// recipe no book can hold is refused the same way. Before: each command had a message of its own.
#[test]
fn unknown_elements_are_refused_with_the_message_of_the_argument() {
    let (mut p, dir) = new_world("rules-names");
    for text in [
        "locate structure x:nope",
        "place structure x:nope",
        "place jigsaw x:nope x:y 1",
        "recipe give @s x:nope",
        "recipe give @s minecraft:repair_item",
        "advancement grant @s only x:nope",
    ] {
        refused(&mut p, text, "argument.resource.not_found");
    }
    refused(&mut p, "locate structure #x:nope", "argument.resource_tag.not_found");
    crate::tests_g3f13::finish(p, dir);
}

/// A pattern of tests that finds none reads: it fails when the command runs.
#[test]
fn a_pattern_without_test_fails_when_it_runs() {
    let (mut p, dir) = new_world("rules-test");
    refused(&mut p, "test run x:nope*", "argument.resource_selector.not_found");
    // Read inside `execute`, which runs nothing here: no refusal is told.
    let (_, _, chat) = operator(&mut p, "execute if entity @e[tag=nobody] run test run x:nope*");
    assert!(!chat.contains("argument.resource_selector.not_found"), "{chat}");
    crate::tests_g3f13::finish(p, dir);
}

/// What the server answers for the arguments it alone knows.
#[test]
fn the_server_suggests_what_it_alone_knows() {
    let (mut p, dir) = new_world("rules-suggestions");
    for text in [
        "summon minecraft:pig 2 -60 2",
        "summon minecraft:pig 3 -60 2",
        "scoreboard objectives add t trigger",
        "scoreboard objectives add d dummy",
        "bossbar add r:bar \"b\"",
        "stopwatch create r:watch",
        "random reset r:seq",
    ] {
        value(&mut p, text);
    }
    for id in ["r:one", "r:two"] {
        operator(&mut p, &format!("execute as @e[type=pig] run attribute @s max_health modifier add {id} 1 add_value"));
    }
    assert_eq!(
        suggested(&mut p, "/attribute @e[type=pig,limit=1] max_health modifier remove "),
        ["r:one", "r:two"],
        "each id once"
    );
    assert_eq!(suggested(&mut p, "/scoreboard players enable @s "), ["t"]);
    value(&mut p, "scoreboard players enable @s t");
    assert!(suggested(&mut p, "/scoreboard players enable @s ").is_empty(), "already allowed");
    assert_eq!(suggested(&mut p, "/trigger "), ["t"]);
    assert_eq!(suggested(&mut p, "/bossbar get "), ["r:bar"]);
    assert_eq!(suggested(&mut p, "/execute store result bossbar "), ["r:bar"]);
    assert_eq!(suggested(&mut p, "/stopwatch query "), ["r:watch"]);
    assert_eq!(suggested(&mut p, "/random value 1..2 r:"), ["r:seq"]);
    assert_eq!(suggested(&mut p, "/advancement grant @s only minecraft:story/mine_stone "), ["get_stone"]);
    let recipes = suggested(&mut p, "/recipe give @s ");
    assert!(recipes.contains(&"minecraft:bread".to_owned()));
    assert!(!recipes.contains(&"minecraft:repair_item".to_owned()), "never in a book");
    crate::tests_g3f13::finish(p, dir);
}

/// A mob turned towards a place keeps that rotation for the tick: its look control waits.
#[test]
fn a_mob_told_where_to_look_is_not_turned_back() {
    let (mut p, dir) = new_world("rules-look");
    value(&mut p, "summon minecraft:pig 4 -60 4");
    let forced = |p: &Probe| p.s.mobs.list.iter().filter(|m| m.look_forced).count();
    assert_eq!(forced(&p), 0);
    value(&mut p, "rotate @e[type=pig,limit=1] facing 4 -60 40");
    assert_eq!(forced(&p), 1);
    crate::tests_g3f13::finish(p, dir);
}
