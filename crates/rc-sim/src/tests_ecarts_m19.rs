//! `/data` and the writing of data (nesting limit, order of the errors, sources merged together,
//! rounding of the numbers shown), text data read as the game reads it, selector rotations,
//! `/spectate`, `/datapack` and the reloads a refused data file cancels.
//! Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use std::path::Path;

use rc_proto::nbt::Nbt;

use crate::blocks::probe::Probe;
use crate::commands::snbt;
use crate::other_dimension_send_tests::new_world;

/// The command run by an operator: did it succeed, and what it sent, as text.
fn run(p: &mut Probe, command: &str) -> (bool, String) {
    let _ = p.take_events();
    let mut src = p.s.player_source();
    src.level = 4;
    let ok = p.s.perform(src, command).0;
    let sent: Vec<String> = p.take_events().iter().map(|e| format!("{e:?}")).collect();
    (ok, sent.join("\n"))
}

fn accepted(p: &mut Probe, command: &str) -> String {
    let (ok, sent) = run(p, command);
    assert!(ok, "{command}: {sent}");
    sent
}

/// The command is refused with the message `key`.
fn refused(p: &mut Probe, command: &str, key: &str) {
    let (ok, sent) = run(p, command);
    let shown = &sent[..sent.len().min(2000)];
    assert!(!ok && sent.contains(&format!("\"{key}\"")), "{command}: {key} expected, got {shown}");
}

fn storage(p: &Probe, id: &str) -> Nbt {
    p.s.cmd.storage.get(id).cloned().unwrap_or(Nbt::Compound(Vec::new()))
}

fn nbt(text: &str) -> Nbt {
    snbt::parse(text).expect(text)
}

fn nested_lists(n: usize) -> String {
    "[".repeat(n) + &"]".repeat(n)
}

// ---- /data ------------------------------------------------------------------------------------

/// A value whose compounds and lists would go past 512 levels is refused before anything changes,
/// the levels of the path included. Before: written at any depth, then unreadable by the game.
#[test]
fn a_value_nested_too_deep_is_refused() {
    let (mut p, _dir) = new_world("m19-depth");
    let too_deep = "arguments.nbtpath.too_deep";
    accepted(&mut p, &format!("data modify storage t:a x set value {}", nested_lists(511)));
    refused(&mut p, &format!("data modify storage t:b x set value {}", nested_lists(512)), too_deep);
    refused(&mut p, &format!("data modify storage t:b x.y set value {}", nested_lists(511)), too_deep);
    assert_eq!(storage(&p, "t:b"), nbt("{}"), "nothing created on the way");
    accepted(&mut p, "data modify storage t:c l set value []");
    refused(&mut p, &format!("data modify storage t:c l append value {}", nested_lists(512)), too_deep);
    accepted(&mut p, &format!("data modify storage t:c l append value {}", nested_lists(511)));
    accepted(&mut p, &format!("data merge storage t:d {{x:{}}}", nested_lists(511)));
    refused(&mut p, &format!("data merge storage t:d {{y:{}}}", nested_lists(512)), too_deep);
    refused(&mut p, &format!("data modify storage t:d z merge value {{y:{}}}", nested_lists(512)), too_deep);
    let Nbt::Compound(fields) = storage(&p, "t:d") else { panic!("compound") };
    assert_eq!(fields.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["x"]);
}

/// With both the source and the target of `data modify` missing, the error is about the source,
/// read first. Before: about the target.
#[test]
fn data_modify_reads_its_source_before_its_target() {
    let (mut p, _dir) = new_world("m19-order");
    accepted(&mut p, "data merge storage t:s {n:5}");
    let nothing_found = "arguments.nbtpath.nothing_found";
    refused(&mut p, "data modify block 1 -60 0 x set from storage t:none y", nothing_found);
    refused(&mut p, "data modify entity @e[tag=none,limit=1] x set from storage t:none y", nothing_found);
    refused(&mut p, "data modify block 1 -60 0 x merge from storage t:s n", "commands.data.block.invalid");
    refused(&mut p, "data modify storage t:s x merge from storage t:s n", "commands.data.modify.expected_object");
}

/// The sources of one `merge` are put together before the target sees them: a compound that comes
/// after a number replaces it, and joins the target's own compound. Before: each source reached the
/// target in turn, and the number wiped the compound the target had.
#[test]
fn sources_of_a_merge_are_put_together_first() {
    let (mut p, _dir) = new_world("m19-merge");
    accepted(&mut p, "data merge storage t:m {s:[{x:5},{x:{p:1}}],t:{x:{z:1}},u:{x:{z:1}}}");
    accepted(&mut p, "data modify storage t:m t merge from storage t:m s[]");
    assert_eq!(storage(&p, "t:m").get("t"), Some(&nbt("{x:{z:1,p:1}}")));
    p.s.cmd.paths.merge_changed = false;
    accepted(&mut p, "data modify storage t:m u merge from storage t:m s[]");
    assert_eq!(storage(&p, "t:m").get("u"), Some(&nbt("{x:{z:1,p:1}}")), "whole copies compared");
}

/// The tags a path lacks are all created before the first one is used: an error on the first
/// leaves the others created, and empty. Before: the creation stopped with the error.
#[test]
fn an_error_on_one_tag_does_not_stop_the_creation_of_the_others() {
    let (mut p, _dir) = new_world("m19-create");
    accepted(&mut p, "data merge storage t:n {l:[{x:5},{}],m:[{k:[]},{k:[]},{k:7}]}");
    refused(&mut p, "data modify storage t:n l[].x append value 1", "commands.data.modify.expected_list");
    assert_eq!(storage(&p, "t:n").get("l"), Some(&nbt("[{x:5},{x:[]}]")));
    accepted(&mut p, "data modify storage t:n m[{k:[]}].k append value 1");
    assert_eq!(storage(&p, "t:n").get("m"), Some(&nbt("[{k:[1]},{k:[1]},{k:7}]")));
}

/// Fixed decimals are rounded half up on the number as written. Before: on its binary value, half
/// to even.
#[test]
fn numbers_shown_with_fixed_decimals_are_rounded_like_the_game() {
    let (mut p, _dir) = new_world("m19-round");
    accepted(&mut p, "data merge storage t:r {n:8}");
    let sent = accepted(&mut p, "data get storage t:r n 0.125");
    assert!(sent.contains("\"0.13\""), "{sent}");
    accepted(&mut p, "worldborder set 100.5");
    let sent = accepted(&mut p, "worldborder get");
    assert!(sent.contains("\"101\""), "{sent}");
    let sent = accepted(&mut p, "worldborder damage buffer 0.125");
    assert!(sent.contains("\"0.13\""), "{sent}");
    let sent = accepted(&mut p, "tick rate 20.25");
    assert!(sent.contains("\"20.3\""), "{sent}");
    let sent = accepted(&mut p, "tp @s 0.0000005 64.0 0.5");
    assert!(sent.contains("\"0.000001\""), "{sent}");
}

// ---- Text data --------------------------------------------------------------------------------

/// The command runs with what its typing accepted: spaces inside a number, a character written as
/// two halves, `uuid(…)`. Before: two readers that did not agree.
#[test]
fn text_data_means_the_same_typed_and_run() {
    let (mut p, _dir) = new_world("m19-snbt");
    for (text, want) in [
        ("- 5", Nbt::Int(-5)),
        ("1 b", Nbt::Byte(1)),
        ("0x 1F", Nbt::Int(31)),
        ("1. 5", Nbt::Double(1.5)),
        (r#""\ud83d\ude00""#, Nbt::String("\u{1F600}".into())),
        (r#""\ud83dx""#, Nbt::String("\u{FFFD}x".into())),
        (r#"uuid("0-0-0-0-1")"#, Nbt::IntArray(vec![0, 0, 0, 1])),
    ] {
        accepted(&mut p, &format!("data modify storage t:v x set value {text}"));
        assert_eq!(storage(&p, "t:v").get("x"), Some(&want), "{text}");
    }
    let typed = |text: &str| {
        let chars: Vec<char> = text.chars().collect();
        rc_commands::snbt::value(&mut rc_commands::reader::Reader::new(&chars, 0)).map_err(|e| e.key)
    };
    for text in [r#""\U00110000""#, r#""\N{NOT A NAME}""#, r#"uuid("x")"#, "{a:01}", "[B;300]"] {
        let refusal = typed(text).expect_err(text);
        assert_eq!(snbt::parse(text), Err(refusal), "{text}");
    }
}

// ---- Selectors, /spectate ---------------------------------------------------------------------

/// Bounds and rotations are compared in single precision. Before: a bound read in double precision
/// never equalled the entity's own 0.1.
#[test]
fn a_rotation_is_found_by_the_number_that_set_it() {
    let (mut p, _dir) = new_world("m19-rotation");
    accepted(&mut p, "summon minecraft:marker 0 -60 0 {Rotation:[12.3f,0.1f],Tags:[\"m\"]}");
    for option in ["x_rotation=0.1", "y_rotation=12.3", "y_rotation=..12.3", "x_rotation=0.1.."] {
        accepted(&mut p, &format!("tag @e[tag=m,{option}] add found"));
        accepted(&mut p, "tag @e[tag=found] remove found");
    }
    refused(&mut p, "tag @e[tag=m,x_rotation=0.2] add found", "argument.entity.notfound.entity");
}

/// With neither the target nor the player found, `/spectate` says so of the target.
#[test]
fn spectate_looks_for_its_target_first() {
    let (mut p, _dir) = new_world("m19-spectate");
    refused(&mut p, "spectate @e[tag=none,limit=1] Nobody", "argument.entity.notfound.entity");
    accepted(&mut p, "summon minecraft:marker 0 -60 0 {Tags:[\"m\"]}");
    refused(&mut p, "spectate @e[tag=m,limit=1] Nobody", "argument.entity.notfound.player");
}

// ---- /datapack --------------------------------------------------------------------------------

fn write_pack(world: &Path, name: &str, files: &[(&str, &str)]) {
    let meta = r#"{"pack":{"description":"p","min_format":121,"max_format":121}}"#;
    for (path, text) in files.iter().copied().chain([("pack.mcmeta", meta)]) {
        let file = world.join("datapacks").join(name).join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
}

/// A pack created or copied while the world runs is unknown until `/datapack list` or `/reload`
/// looks at the folder again. Before: every command looked.
#[test]
fn a_new_pack_is_known_once_listed() {
    let (mut p, _dir) = new_world("m19-known");
    accepted(&mut p, "datapack create p \"a pack\"");
    refused(&mut p, "datapack create p \"a pack\"", "commands.datapack.create.already_exists");
    refused(&mut p, "datapack enable \"file/p\"", "commands.datapack.unknown");
    let offered = |p: &mut Probe, text: &str| {
        p.s.compute_suggestions(text, 4).list.into_iter().map(|s| s.text).collect::<Vec<_>>()
    };
    assert!(!offered(&mut p, "datapack enable ").contains(&"\"file/p\"".to_owned()));
    let sent = accepted(&mut p, "datapack list available");
    assert!(sent.contains("file/p"), "{sent}");
    assert!(offered(&mut p, "datapack enable ").contains(&"\"file/p\"".to_owned()));
    accepted(&mut p, "datapack enable 'file/p'");
    assert_eq!(p.s.cmd.packs.selected, ["vanilla", "file/p"]);
    assert_eq!(offered(&mut p, "datapack disable "), ["\"file/p\"", "vanilla"]);
    refused(&mut p, "datapack enable \"file/p\"", "commands.datapack.enable.failed");
}

/// The pack a new one is placed next to must be enabled, and no feature pack: the game checks it
/// like a pack to disable. Before: "unknown" for a disabled one, accepted for a feature pack.
#[test]
fn a_pack_goes_next_to_one_that_could_be_disabled() {
    let (mut p, dir) = new_world("m19-next-to");
    for name in ["a", "b"] {
        write_pack(&dir, name, &[]);
    }
    accepted(&mut p, "datapack list");
    refused(&mut p, "datapack enable \"file/a\" after \"file/b\"", "commands.datapack.disable.failed");
    refused(&mut p, "datapack enable \"file/a\" after \"file/c\"", "commands.datapack.unknown");
    refused(&mut p, "datapack enable trade_rebalance", "commands.datapack.enable.failed.no_flags");
    accepted(&mut p, "datapack enable \"file/b\"");
    accepted(&mut p, "datapack enable \"file/a\" before \"file/b\"");
    assert_eq!(p.s.cmd.packs.selected, ["vanilla", "file/a", "file/b"]);
    // The base pack goes back under the others.
    accepted(&mut p, "datapack disable vanilla");
    accepted(&mut p, "datapack enable vanilla");
    assert_eq!(p.s.cmd.packs.selected, ["vanilla", "file/a", "file/b"]);
    p.s.features.push("minecraft:trade_rebalance".into());
    p.s.cmd.packs.selected.push("trade_rebalance".into());
    accepted(&mut p, "datapack disable \"file/a\"");
    refused(&mut p, "datapack enable \"file/a\" after trade_rebalance", "commands.datapack.disable.failed.feature");
}

// ---- Refused reloads --------------------------------------------------------------------------

/// One wrong file among the data read again cancels the whole reload: the pack is not enabled and
/// the recipes and advancements of before stay. Before: the wrong file alone was left out.
#[test]
fn one_wrong_file_cancels_the_reload() {
    let (mut p, dir) = new_world("m19-reload");
    let failure = "commands.reload.failure";
    // The item alone for the stack, and ids without their namespace: read too.
    let recipe = r#"{"type":"stonecutting","ingredient":"stone","result":"stick"}"#;
    let shown =
        r#"{"display":{"icon":"stone","title":"t","description":"d"},"criteria":{"c":{"trigger":"impossible"}}}"#;
    let root = shown.replace(r#""title""#, r#""background":"block/stone","title""#);
    let known = |p: &Probe, id: &str| p.s.life.recipes.index(id).is_some();

    write_pack(&dir, "a", &[("data/t/recipe/old.json", recipe), ("data/t/advancement/root.json", &root)]);
    accepted(&mut p, "datapack list");
    let sent = accepted(&mut p, "datapack enable \"file/a\"");
    assert!(!sent.contains(failure), "{sent}");
    let old = &p.s.life.recipes.list[p.s.life.recipes.index("t:old").expect("recipe read")];
    let stick = |r: &crate::recipes::Template| (r.id.as_str(), r.count) == ("minecraft:stick", 1);
    assert!(matches!(&old.body, crate::recipes::Body::Stonecut { result, .. } if stick(result)));

    for (file, wrong) in [
        ("recipe/x", "{"),
        ("recipe/x", r#"{"type":"stonecutting","ingredient":"stone","result":"stikc"}"#),
        ("loot_table/x", r#"{"pools":[{"rolls":1,"entries":[{"type":"loot_table","value":"t:x"}]}]}"#),
        ("advancement/x", shown),
        ("advancement/x", r#"{"criteria":{"c":{"trigger":"ticks"}}}"#),
    ] {
        let file = format!("data/t/{file}.json");
        write_pack(&dir, "b", &[("data/t/recipe/new.json", recipe), (&file, wrong)]);
        accepted(&mut p, "datapack list");
        let sent = accepted(&mut p, "datapack enable \"file/b\"");
        assert!(sent.contains(failure), "{file}: {wrong}\n{sent}");
        assert_eq!(p.s.cmd.packs.selected, ["vanilla", "file/a"], "{file}: {wrong}");
        assert!(known(&p, "t:old") && !known(&p, "t:new"), "{file}: {wrong}");
        std::fs::remove_dir_all(dir.join("datapacks").join("b")).unwrap();
    }

    // The same with `/reload`, on a pack already enabled, until the file is put right.
    let more = [("data/t/recipe/new.json", recipe), ("data/t/advancement/root.json", shown)];
    write_pack(&dir, "a", &more);
    assert!(accepted(&mut p, "reload").contains(failure));
    assert!(!known(&p, "t:new"));
    accepted(&mut p, "advancement grant @s only t:root");
    write_pack(&dir, "a", &[("data/t/advancement/root.json", &root)]);
    assert!(!accepted(&mut p, "reload").contains(failure));
    assert!(known(&p, "t:old") && known(&p, "t:new"));
}
