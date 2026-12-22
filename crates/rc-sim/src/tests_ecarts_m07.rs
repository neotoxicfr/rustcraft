//! Item data on its way to the client: partial predicates on an absent component, component
//! values checked and kept in the game's own form, every component sent and read back.

use rc_commands::component_net;
use rc_commands::component_value::{component, predicate, tag_of, tag_text};
use rc_proto::nbt::Nbt;

use crate::commands::itempred::ItemPred;
use crate::player::Stack;

fn stack(id: &str, components: Vec<(&str, Nbt)>) -> Stack {
    let c: Vec<_> = components.into_iter().map(|(k, v)| (format!("minecraft:{k}"), v)).collect();
    Stack { id: format!("minecraft:{id}"), count: 1, components: (!c.is_empty()).then_some(Nbt::Compound(c)) }
}

/// A partial predicate of a component the item does not carry fails, whatever little it asks:
/// `clear @s *[container~{}]` used to take the whole inventory.
#[test]
fn partial_predicate_of_an_absent_component_fails() {
    let (p, _dir) = crate::tests_g3f13::open("m07-absent");
    let test = |pred: &str, s: &Stack| p.s.item_pred_test(&ItemPred::parse(pred), s);
    let stick = stack("stick", vec![]);
    for pred in [
        "container~{}",
        "container~{items:{size:0}}",
        "bundle_contents~{items:{size:{max:3}}}",
        "stored_enchantments~[]",
        "enchantments~[{levels:{min:1}}]",
    ] {
        assert!(!test(&format!("*[{pred}]"), &stick), "{pred} matched a stick");
    }
    // Every ordinary item carries an (empty) enchantment list by default, a shulker box an empty
    // container, and free data is compared as an empty compound.
    assert!(test("*[enchantments~[]]", &stick));
    assert!(test("*[custom_data~{}]", &stick));
    assert!(test("*[container~{items:{size:0}}]", &stack("shulker_box", vec![])));
}

/// The answers of the game (`tools/extractor/item_oracle`) to every kind of component, partial
/// predicate and text, well written or not.
const ANSWERS: &str = include_str!("tests_ecarts_m07/item_data.tsv");

fn answers() -> impl Iterator<Item = Vec<&'static str>> {
    ANSWERS.lines().filter(|l| !l.starts_with('#')).map(|l| l.split('\t').collect())
}

fn written(text: &str) -> Nbt {
    let chars: Vec<char> = text.chars().collect();
    let v = rc_commands::snbt::value(&mut rc_commands::reader::Reader::new(&chars, 0));
    tag_of(&v.unwrap_or_else(|e| panic!("{text}: {e:?}")))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

/// Every written value is refused with the game's message, or kept in the game's form: this is
/// what a command says and what a stack holds once read.
#[test]
fn written_values_are_read_like_the_game() {
    let (p, _dir) = crate::tests_g3f13::open("m07-values");
    let d = &p.s.cmd.data;
    let mut wrong = Vec::new();
    for c in answers() {
        let read = |v: &Nbt| match c[0] {
            "component" => component(c[1], v, Some(d)).expect("saved component"),
            "predicate" => predicate(c[1], v, Some(d)),
            _ => rc_commands::text_schema::read(v, Some(d)),
        };
        if !matches!(c[0], "component" | "predicate" | "text") {
            continue;
        }
        let r = read(&written(c[2]));
        let kept = r.value.as_ref().map_or_else(|| "-".to_owned(), tag_text);
        let (error, value) = match c[3] {
            "ok" => (None, c[4]),
            _ => (Some(c[4]), c[5]),
        };
        // The answers hold on one line.
        let r = rc_commands::component_value::Read { error: r.error.map(|e| e.replace('\n', "\\n")), ..r };
        if r.error.as_deref() != error || kept != value {
            wrong.push(format!("{} {} {}\n  game: {error:?} {value}\n  ours: {:?} {kept}", c[0], c[1], c[2], r.error));
        }
    }
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

/// Every component the game saves goes to the client in the game's own bytes, and comes back from
/// the creative inventory as it was: written books, bundles, heads, attributes… used to be left
/// out, and lost once handled in creative.
#[test]
fn every_component_is_sent_and_read_back() {
    let (p, _dir) = crate::tests_g3f13::open("m07-sent");
    let ids = p.s.life.codec.numbers(&p.s.life.items);
    let mut wrong = Vec::new();
    let mut kinds = std::collections::BTreeSet::new();
    for c in answers().filter(|c| c[0] != "predicate" && c[3] == "ok") {
        if !matches!(c[0], "component" | "text") {
            continue;
        }
        let id = if c[0] == "text" { "custom_name" } else { c[1] };
        kinds.insert(id);
        let value = written(c[4]);
        let game = unhex(c[5]);
        let sent = component_net::encode(id, &value, &ids);
        // The entries of a map have no order: its bytes may then follow another one.
        let same = sent.as_deref().is_some_and(|b| {
            b == game
                || b.len() == game.len()
                    && component_net::decode(id, b, &ids).as_ref().map(tag_text) == Some(tag_text(&value))
        });
        let back = component_net::decode(id, &game, &ids).as_ref().map(tag_text);
        if !same || back.as_deref() != Some(c[4]) {
            wrong.push(format!(
                "{id} {}\n  game: {}\n  ours: {}\n  back: {back:?}",
                c[4],
                c[5],
                sent.map_or_else(|| "nothing".to_owned(), |b| hex(&b))
            ));
        }
    }
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
    let all = &p.s.life.items.data.registry("minecraft:data_component_type").unwrap().entries;
    let missing: Vec<_> = all
        .iter()
        .filter(|n| !kinds.contains(n.strip_prefix("minecraft:").unwrap()) && !rc_commands::components::is_transient(n))
        .collect();
    assert!(missing.is_empty(), "never tried: {missing:?}");
}

/// `item[…]` and `*[…]` typed in a command: accepted or refused with the game's message, at its
/// position.
#[test]
fn item_arguments_are_refused_like_the_game() {
    use rc_proto_v777::commands::ArgType;
    let (p, _dir) = crate::tests_g3f13::open("m07-arguments");
    let source = rc_commands::parse::Source { restricted: true, selectors: true };
    let mut wrong = Vec::new();
    for c in answers() {
        let kind = match c[0] {
            "item" => ArgType::ItemStack,
            "match" => ArgType::ItemPredicate,
            _ => continue,
        };
        let chars: Vec<char> = c[2].chars().collect();
        let mut r = rc_commands::reader::Reader::new(&chars, 0);
        let read = rc_commands::args::parse(&kind, &mut r, &p.s.cmd.data, source);
        let answer = read.map_err(|e| crate::commands::log_text(&e, &chars));
        let game = if c[3] == "ok" { Ok(()) } else { Err(c[4].to_owned()) };
        if answer != game {
            wrong.push(format!("{}\n  game: {game:?}\n  ours: {answer:?}", c[2]));
        }
    }
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

fn run(p: &mut crate::blocks::probe::Probe, c: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, c).0
}

/// A value typed in any way is kept in the game's form: stacks that mean the same are the same,
/// and stack together.
#[test]
fn typed_components_take_the_game_form() {
    let (p, _dir) = crate::tests_g3f13::open("m07-canonical");
    let read = |text: &str| p.s.item_input(text, 1).expect("item");
    let of = |text: &str, name: &str| read(text).components.and_then(|c| c.get(&format!("minecraft:{name}")).cloned());
    assert_eq!(of("stone[damage=5b]", "damage"), Some(Nbt::Int(5)));
    assert_eq!(read("stone[custom_name={text:\"A\"}]"), read("stone[custom_name=\"A\"]"));
    assert_eq!(
        read("stone[food={nutrition:1b,saturation:1,can_always_eat:false}]"),
        read("stone[food={nutrition:1,saturation:1.0f}]"),
    );
    // The default of the item written in another type goes away.
    assert_eq!(read("diamond_sword[max_stack_size=1b]").components, None);
    // An exact test compares the two values in that form too.
    let named = stack("stone", vec![("custom_name", Nbt::String("A".into()))]);
    assert!(p.s.item_pred_test(&ItemPred::parse("*[custom_name={text:\"A\"}]"), &named));
    let apple = "*[food={nutrition:4,saturation:2.4,can_always_eat:false}]";
    assert!(p.s.item_pred_test(&ItemPred::parse(apple), &stack("apple", vec![])));
}

/// A stack read from a chest written by hand: a component the game refuses goes alone, one half
/// good keeps its good half, and an open menu finds nothing to send again.
#[test]
fn stack_read_from_disk_loses_only_the_bad_component() {
    let (_p, _dir) = crate::tests_g3f13::open("m07-disk");
    let raw = written(
        "{id:\"minecraft:stone\",count:2,components:{\"minecraft:damage\":\"x\",\"minecraft:custom_name\":{text:\"A\"},\
         \"minecraft:enchantments\":{sharpness:3b,unbreaking:0},\"minecraft:nope\":1}}",
    );
    let read = Stack::from_nbt(&raw).expect("stack");
    let kept = written("{\"minecraft:custom_name\":\"A\",\"minecraft:enchantments\":{\"minecraft:sharpness\":3}}");
    assert_eq!((read.count, read.components.as_ref()), (2, Some(&kept)));
    assert_ne!(Stack::decodes_to(&raw, Some(&read)), Some(false), "sent again at every tick");
    assert_eq!(Stack::decodes_to(&read.to_nbt(None), Some(&read)), Some(true), "told without decoding");
}

/// Loot function `set_components`: the JSON number takes the type of the component.
#[test]
fn loot_components_take_the_game_form() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-loot");
    assert!(run(&mut p, "item replace entity @a weapon.mainhand with stick"));
    let c = "item modify entity @a weapon.mainhand {type:\"minecraft:set_components\",\
             components:{minimum_attack_charge:1,custom_name:{text:\"A\"}}}";
    assert!(run(&mut p, c));
    let held = p.s.slots[36 + p.s.held as usize].clone().expect("stick");
    let want = written("{\"minecraft:minimum_attack_charge\":1.0f,\"minecraft:custom_name\":\"A\"}");
    assert!(crate::items::same(&held, &Stack { components: Some(want), ..held.clone() }), "{held:?}");
}

/// Texts typed in a command: refused as they are read, with the reason, instead of running with
/// a hole in them.
#[test]
fn command_texts_are_checked_when_read() {
    use rc_proto_v777::commands::ArgType;
    let (mut p, _dir) = crate::tests_g3f13::open("m07-texts");
    let source = rc_commands::parse::Source { restricted: true, selectors: true };
    let read = |kind: &ArgType, text: &str| {
        let chars: Vec<char> = text.chars().collect();
        let mut r = rc_commands::reader::Reader::new(&chars, 0);
        let e = rc_commands::args::parse(kind, &mut r, &p.s.cmd.data, source).err()?;
        Some((e.key, e.args.join(" "), e.cursor))
    };
    let invalid = "argument.component.invalid";
    for (text, why) in [
        ("{text:\"a\",color:\"foo\"}", "Invalid color name: foo"),
        (
            "{selector:\"@e[bad]\"}",
            "Failed to parse either. First: Failed to parse either. First: Not a string; \
            Second: Not a list: {selector:\"@e[bad]\"}; Second: No matching codec found",
        ),
        ("{text:\"a\",click_event:{action:\"change_page\",page:0}}", "Value must be positive: 0"),
    ] {
        assert_eq!(read(&ArgType::Component, text), Some((invalid, why.to_owned(), Some(0))), "{text}");
    }
    assert_eq!(read(&ArgType::Component, "{text:\"a\",color:\"red\"}"), None);
    let style = Some(("argument.style.invalid", "Invalid color name: foo".to_owned(), Some(0)));
    assert_eq!(read(&ArgType::Style, "{color:\"foo\"}"), style);
    assert_eq!(read(&ArgType::Style, "{color:\"red\"}"), None);
    assert!(!run(&mut p, "tellraw @a {text:\"a\",color:\"foo\"}"));
}

/// The text shown on hover is resolved like the rest, at every level; data read as a text must be
/// one; a text quoting itself without end stops at the game's limit.
#[test]
fn hover_and_interpreted_texts_are_resolved() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-hover");
    for c in [
        "scoreboard objectives add o dummy",
        "scoreboard players set #a o 7",
        "data merge storage m07:s {n:5,t:\"x\",o:{b:1}}",
    ] {
        assert!(run(&mut p, c), "{c}");
    }
    let src = p.s.server_source();
    let hover = "hover_event:{action:\"show_text\",value:{score:{name:\"#a\",objective:\"o\"}}}";
    let text = written(&format!("{{text:\"s\",{hover},extra:[{{text:\"t\",{hover}}}]}}"));
    let done = p.s.resolve_component(&src, &text, None, 0).unwrap_or_else(|_| panic!("refused"));
    let shown = |n: &Nbt| n.get("hover_event").and_then(|h| h.get("value")).cloned();
    assert_eq!(shown(&done), Some(Nbt::String("7".into())));
    let Some(Nbt::List(extra)) = done.get("extra") else { panic!("children lost") };
    assert_eq!(shown(&extra[0]), Some(Nbt::String("7".into())));
    // A sprite's fallback is a text.
    let sprite = written("{sprite:\"a:b\",fallback:{score:{name:\"#a\",objective:\"o\"}}}");
    let done = p.s.resolve_component(&src, &sprite, None, 0).unwrap_or_else(|_| panic!("refused"));
    assert_eq!(done.get("fallback"), Some(&Nbt::String("7".into())));

    let mut quoted = |path: &str, depth: u32| {
        let text = written(&format!("{{nbt:\"{path}\",storage:\"m07:s\",interpret:true}}"));
        p.s.resolve_component(&src, &text, None, depth).unwrap_or_else(|_| panic!("refused"))
    };
    let string = |s: &str| Nbt::String(s.into());
    assert_eq!(quoted("t", 0), string("x"));
    assert_eq!(quoted("n", 0), string(""), "a number is no text");
    assert_eq!(quoted("o", 0), string(""), "an object without contents is no text");
    p.s.cmd.nbt_texts = 65_537;
    let mut quoted = |depth: u32| {
        let text = written("{nbt:\"t\",storage:\"m07:s\",interpret:true}");
        p.s.resolve_component(&src, &text, None, depth).unwrap_or_else(|_| panic!("refused"))
    };
    assert_eq!(quoted(1), string(""), "past the limit");
    assert_eq!(quoted(0), string("x"), "a new text starts again");
}

/// Sign written by a command or placed with its data: its lines are resolved once and kept so,
/// when it allows operator features; a line that fails keeps its text.
#[test]
fn sign_written_in_a_loaded_world_is_resolved() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-sign");
    for c in [
        "scoreboard objectives add o dummy",
        "scoreboard players set #a o 7",
        "summon minecraft:pig 5 -60 5 {NoAI:1b}",
        "summon minecraft:pig 6 -60 5 {NoAI:1b}",
    ] {
        assert!(run(&mut p, c), "{c}");
    }
    let score = "{score:{name:\"#a\",objective:\"o\"}}";
    let many = "{score:{name:\"@e[type=pig]\",objective:\"o\"}}";
    let faces = format!(
        "front_text:{{messages:[{score},\"b\",{many},\"\"],filtered_messages:[\"\",{score},\"\",\"\"]}},\
         back_text:{{messages:[\"\",\"\",\"\",{score}]}}"
    );
    let line = |p: &crate::blocks::probe::Probe, at: [i32; 3], face: &str, key: &str, i: usize| {
        let Some(Nbt::List(l)) = p.s.be_get(at).and_then(|b| b.get(face)?.get(key).cloned()) else { panic!("no text") };
        l[i].clone()
    };
    let seven = Nbt::String("7".into());
    assert!(run(&mut p, &format!("setblock 2 -60 2 minecraft:oak_sign{{allow_op_features:1b,{faces}}}")));
    let at = [2, -60, 2];
    assert_eq!(line(&p, at, "front_text", "messages", 0), seven);
    assert_eq!(line(&p, at, "front_text", "messages", 1), Nbt::String("b".into()));
    assert_eq!(line(&p, at, "front_text", "messages", 2), written(many), "a line that fails stays");
    assert_eq!(line(&p, at, "front_text", "filtered_messages", 1), seven);
    assert_eq!(line(&p, at, "back_text", "messages", 3), seven);
    // Changed later by another command.
    assert!(run(&mut p, "scoreboard players set #a o 8"));
    assert!(run(&mut p, &format!("data modify block 2 -60 2 back_text.messages[0] set value {score}")));
    assert_eq!(line(&p, at, "back_text", "messages", 0), Nbt::String("8".into()));
    assert_eq!(line(&p, at, "back_text", "messages", 3), seven, "resolved once");
    // Without the right to operator features: kept as written.
    assert!(run(&mut p, &format!("setblock 3 -60 2 minecraft:oak_sign{{{faces}}}")));
    assert_eq!(line(&p, [3, -60, 2], "front_text", "messages", 0), written(score));
    // Placed from an item: its texts are components, those of its block data do not stay.
    assert!(run(&mut p, "setblock 4 -60 2 minecraft:oak_sign"));
    p.s.game_mode = 1;
    p.s.cmd.op = 4;
    let data = written(&format!("{{id:\"minecraft:sign\",allow_op_features:1b,{faces}}}"));
    let front = written("{messages:[\"c\",\"\",\"\",\"\"]}");
    let placed = stack("oak_sign", vec![("block_entity_data", data), ("sign_text_front", front)]);
    p.s.placed_components([4, -60, 2], &placed);
    assert_eq!(line(&p, [4, -60, 2], "front_text", "messages", 0), Nbt::String("c".into()));
    assert_eq!(p.s.be_get([4, -60, 2]).and_then(|b| b.get("back_text")), None);
}
