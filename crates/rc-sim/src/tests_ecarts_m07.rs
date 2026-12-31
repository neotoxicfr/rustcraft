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
    use rc_packets::commands::ArgType;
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
    use rc_packets::commands::ArgType;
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
    // The game resolves the plain lines twice: the filtered version written beside them is lost.
    let filtered = |p: &crate::blocks::probe::Probe, at| p.s.be_get(at)?.get("front_text")?.get("filtered_messages").cloned();
    assert_eq!(filtered(&p, at), None);
    assert_eq!(line(&p, at, "back_text", "messages", 3), seven);
    // Changed later by another command.
    assert!(run(&mut p, "scoreboard players set #a o 8"));
    assert!(run(&mut p, &format!("data modify block 2 -60 2 back_text.messages[0] set value {score}")));
    assert_eq!(line(&p, at, "back_text", "messages", 0), Nbt::String("8".into()));
    assert_eq!(line(&p, at, "back_text", "messages", 3), seven, "resolved once");
    // Without the right to operator features: kept as written.
    assert!(run(&mut p, &format!("setblock 3 -60 2 minecraft:oak_sign{{{faces}}}")));
    assert_eq!(line(&p, [3, -60, 2], "front_text", "messages", 0), written(score));
    assert_eq!(filtered(&p, [3, -60, 2]), Some(written(&format!("[\"\",{score},\"\",\"\"]"))));
    // Placed from an item: its texts are components, those of its block data do not stay.
    assert!(run(&mut p, "setblock 4 -60 2 minecraft:oak_sign"));
    p.s.game_mode = 1;
    p.s.cmd.op = 4;
    let data = written(&format!("{{id:\"minecraft:sign\",allow_op_features:1b,{faces}}}"));
    let front = written("{messages:[\"c\",\"\",\"\",\"\"]}");
    let placed = stack("oak_sign", vec![("block_entity_data", data), ("sign_text_front", front)]);
    p.s.placed_components([4, -60, 2], &placed, p.s.can_use_game_master_blocks());
    assert_eq!(line(&p, [4, -60, 2], "front_text", "messages", 0), Nbt::String("c".into()));
    assert_eq!(p.s.be_get([4, -60, 2]).and_then(|b| b.get("back_text")), None);
}

/// Components of a data file written in every way a pack may: styled text for a plain one, a whole
/// number for a real, a field equal to its default, an identifier without its namespace.
const LOOSE: &str = r#"{"minecraft:custom_name":{"text":"A"},"food":{"nutrition":1,"saturation":2,"can_always_eat":false},
    "minecraft:attribute_modifiers":[{"type":"armor","id":"x","amount":0.1,"operation":"add_value"}],
    "minecraft:custom_data":{"a":1,"b":2.0,"c":0.1,"d":300}}"#;

/// The same in the game's form.
fn exact() -> Nbt {
    written(
        "{\"minecraft:custom_name\":\"A\",\"minecraft:food\":{nutrition:1,saturation:2.0f},\
         \"minecraft:attribute_modifiers\":[{type:\"minecraft:armor\",id:\"minecraft:x\",amount:0.1d,operation:\"add_value\"}],\
         \"minecraft:custom_data\":{a:1b,b:2b,c:0.1d,d:300s}}",
    )
}

/// The stack as the world gives it back once saved and loaded again.
fn reloaded(s: &Stack) -> Stack {
    Stack::from_nbt(&s.to_nbt(None)).expect("stack")
}

/// What a recipe of a pack makes is the same item once the world is loaded again: a furnace whose
/// output came back from the disk used to stop for good, its result no longer equal to the recipe.
#[test]
fn recipe_results_take_the_game_form() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-recipes");
    let result = format!(r#""result":{{"id":"minecraft:paper","count":1,"components":{LOOSE}}}"#);
    let output = format!(r#""output":{{"id":"minecraft:paper","components":{LOOSE}}}"#);
    let files = [
        (
            "recipe/cook",
            format!(r#"{{"type":"minecraft:smelting","ingredient":"minecraft:stick","cookingtime":1,{result}}}"#),
        ),
        (
            "recipe/plain",
            format!(r#"{{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:stick"],{result}}}"#),
        ),
        (
            "recipe/over",
            r#"{"type":"minecraft:crafting_transmute","input":"minecraft:apple","material":"minecraft:stick",
                "result":{"id":"minecraft:apple","components":{"minecraft:max_stack_size":64,"!minecraft:lore":{}}}}"#
                .to_owned(),
        ),
        (
            "recipe/brew",
            format!(
                r#"{{"type":"minecraft:brewing","input":{{"item":"minecraft:potion"}},"reagent":{{"item":"minecraft:stick"}},{output}}}"#
            ),
        ),
        (
            "recipe/smith",
            format!(
                r#"{{"type":"minecraft:smithing_transform","template":"minecraft:stick","base":"minecraft:stone",
                    "addition":"minecraft:apple",{result}}}"#
            ),
        ),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let pack = crate::datapack::DataPack::from_files(&files);
    let recipes = crate::recipes::Recipes::load(&pack, &p.s.life.items);
    let want = Stack { id: "minecraft:paper".into(), count: 1, components: Some(exact()) };
    let made = |grid: &[Option<Stack>]| recipes.craft(&p.s.life.items, grid, 2, &|_| None).expect("recipe").1;

    let crafted = made(&[Some(stack("stick", vec![])), None, None, None]);
    assert!(crate::items::same(&crafted, &want), "{crafted:?}");
    assert!(crate::items::same(&crafted, &reloaded(&crafted)));
    // Laid over another stack, a value equal to the item's default resets the stack's own, and a
    // removal removes.
    let apple = stack("apple", vec![("max_stack_size", Nbt::Int(5)), ("lore", written("[\"l\"]"))]);
    let bare = stack("apple", vec![("!lore", written("{}"))]);
    let bare = Stack { components: bare.components.map(|_| written("{\"!minecraft:lore\":{}}")), ..bare };
    let over = made(&[Some(apple), Some(stack("stick", vec![])), None, None]);
    assert!(crate::items::same(&over, &bare), "{over:?}");

    let stations = crate::stations::Data::load(&pack, &p.s.life.items, &recipes, &[]);
    let brewed = crate::stations::brew_output(&stations.brewing[0]);
    assert!(crate::items::same(&brewed, &want), "{brewed:?}");
    let crate::stations::SmithKind::Transform { components, .. } = &stations.smithing[0].kind else { panic!("kind") };
    let forged = Stack { components: components.clone(), ..want.clone() };
    assert!(crate::items::same(&forged, &want), "{forged:?}");
    assert!(crate::items::same(
        &crate::items::stack_of_json(&want.id, 1, &serde_json::from_str(LOOSE).unwrap()),
        &want
    ));

    p.s.life.recipes = recipes;
    let at = [2, -60, 2];
    assert!(run(&mut p, "setblock 2 -60 2 minecraft:furnace"));
    p.s.ensure_furnace_at(at);
    let sticks = Stack { count: 2, ..stack("stick", vec![]) };
    p.s.life.furnaces.get_mut(&at).expect("furnace").items = [Some(sticks), Some(stack("coal", vec![])), None];
    for done in 1..=2 {
        for _ in 0..10 {
            p.s.furnace_tick(at);
            if p.s.life.furnaces[&at].items[2].as_ref().is_some_and(|s| s.count == done) {
                break;
            }
        }
        let out = &mut p.s.life.furnaces.get_mut(&at).expect("furnace").items[2];
        assert_eq!(out.as_ref().map(|s| s.count), Some(done), "stopped before item {done}");
        *out = out.as_ref().map(reloaded);
    }
}

/// A price written by hand or by a pack is paid with the item a command or the disk gives.
#[test]
fn prices_take_the_game_form() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-trades");
    let offer = written(
        "{buy:{id:\"minecraft:emerald\",components:{\"minecraft:custom_name\":{text:\"A\"}}},\
          buyB:{id:\"minecraft:diamond_sword\",components:{damage:5b,max_stack_size:1b}},\
          sell:{id:\"minecraft:stick\",count:1,components:{\"minecraft:custom_name\":{text:\"B\"}}}}",
    );
    let offer = crate::mobs::trades::Offer::from_nbt(&offer).expect("offer");
    let given = |text: &str| p.s.item_input(text, 1);
    let paid = |a: &str, b: &str| offer.satisfied_by(&p.s.life.items, given(a).as_ref(), given(b).as_ref());
    // The sword's own stack size is its default: asked for, and held.
    assert!(paid("emerald[custom_name={text:\"A\"}]", "diamond_sword[damage=5]"));
    assert!(!paid("emerald", "diamond_sword[damage=5]"));
    assert!(!paid("emerald[custom_name=\"A\"]", "diamond_sword"));

    let trade = format!(
        r#"{{"wants":{{"id":"minecraft:emerald","components":{LOOSE}}},"gives":{{"id":"minecraft:paper","components":{LOOSE}}}}}"#
    );
    p.s.life.pack.insert_test_file("villager_trade/m07", &trade);
    let mut rng = crate::rng::Rng::from_parts(1, 2);
    let drawn = p.s.draw_trade_offer("minecraft:m07", "plains", [0; 3], &mut rng).expect("offer");
    let paper = Stack { id: "minecraft:paper".into(), count: 1, components: Some(exact()) };
    assert!(crate::items::same(&drawn.result, &paper), "{:?}", drawn.result);
    assert!(drawn.cost_a.test(Some(&Stack { id: "minecraft:emerald".into(), ..paper })), "{:?}", drawn.cost_a);
}

/// The exact components a predicate of a pack asks for are read like those of an item.
#[test]
fn json_predicates_read_components_like_an_item() {
    let (p, _dir) = crate::tests_g3f13::open("m07-json");
    let test = |components: &str, s: &Stack| {
        let asked: serde_json::Value = serde_json::from_str(&format!(r#"{{"components":{components}}}"#)).unwrap();
        p.s.p_item(&asked, Some(s))
    };
    let loose = Stack { id: "minecraft:paper".into(), count: 1, components: Some(exact()) };
    assert!(test(LOOSE, &loose));
    let apple = r#"{"minecraft:food":{"nutrition":4,"saturation":2.4,"can_always_eat":false}}"#;
    assert!(test(apple, &stack("apple", vec![])), "the item's own value");
    let boots = r#"{"minecraft:max_damage":429,"minecraft:max_stack_size":1}"#;
    assert!(test(boots, &stack("diamond_boots", vec![])));
    // A name is a text, not an identifier.
    let stone = stack("stick", vec![("custom_name", Nbt::String("minecraft:stone".into()))]);
    assert!(!test(r#"{"minecraft:custom_name":"stone"}"#, &stone));
    assert!(test(r#"{"minecraft:custom_name":"minecraft:stone"}"#, &stone));
}

/// Free data typed in a command keeps its number types where the command holds a whole predicate
/// or function; the numbers of a data file take the smallest type.
#[test]
fn free_data_keeps_its_number_types() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-free");
    let held = |p: &crate::blocks::probe::Probe| p.s.slots[36 + p.s.held as usize].clone().expect("stick").components;
    for function in [
        "{type:\"minecraft:set_components\",components:{custom_data:{a:1,b:2s}}}",
        "{type:\"minecraft:set_custom_data\",tag:{a:1,b:2s}}",
    ] {
        assert!(run(&mut p, "item replace entity @a weapon.mainhand with stick"));
        assert!(run(&mut p, &format!("item modify entity @a weapon.mainhand {function}")), "{function}");
        assert_eq!(held(&p), Some(written("{\"minecraft:custom_data\":{a:1,b:2s}}")), "{function}");
    }
    let bag = stack(
        "chest",
        vec![(
            "container",
            written("[{slot:0,item:{id:\"minecraft:stick\",components:{\"minecraft:custom_data\":{a:1}}}}]"),
        )],
    );
    let test = |pred: &str| p.s.item_pred_test(&ItemPred::parse(pred), &bag);
    assert!(test("*[container~{items:{contains:[{predicates:{custom_data:{a:1}}}]}}]"));
    assert!(!test("*[container~{items:{contains:[{predicates:{custom_data:{a:1b}}}]}}]"));
}

/// A rocket's flight duration is a byte without sign: 200, kept as -56, flies for ten seconds.
#[test]
fn long_flights_stay_long() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-rocket");
    let rocket = p.s.item_input("firework_rocket[fireworks={flight_duration:200}]", 1).expect("rocket");
    let asks = |range: &str| -> serde_json::Value {
        serde_json::from_str(&format!(r#"{{"predicates":{{"minecraft:fireworks":{{"flight_duration":{range}}}}}}}"#))
            .unwrap()
    };
    assert!(p.s.p_item(&asks(r#"{"min":200}"#), Some(&rocket)));
    assert!(!p.s.p_item(&asks(r#"{"max":199}"#), Some(&rocket)));
    let life = p.s.new_firework([0.5, -50.0, 0.5], rocket, None, false).fw_lifetime;
    assert!((2010..=2021).contains(&life), "{life} ticks");
}

/// The item picked from a block written by hand is the one the disk gives back.
#[test]
fn picked_block_takes_the_game_form() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-pick");
    assert!(run(&mut p, "setblock 2 -60 2 minecraft:chest{CustomName:{text:\"A\"}}"));
    p.s.be_get_mut([2, -60, 2]).expect("chest").clone_from(&written(
        "{id:\"minecraft:chest\",x:2,y:-60,z:2,CustomName:{text:\"A\"},Items:[{Slot:0b,id:\"minecraft:stick\",count:1b}]}",
    ));
    p.s.game_mode = 1;
    p.s.pick_block([2, -60, 2], true);
    let picked = p.s.slots.iter().flatten().find(|s| s.id == "minecraft:chest").expect("picked").clone();
    let name = picked.components.as_ref().and_then(|c| c.get("minecraft:custom_name")).cloned();
    assert_eq!(name, Some(Nbt::String("A".into())), "{picked:?}");
    assert!(crate::items::same(&picked, &reloaded(&picked)), "{picked:?}");
}

/// A block placed from an item takes its contents, name, lock… from the item's components: the same
/// fields written in its block data do not stay, while the others and sealed loot do.
#[test]
fn placed_block_keeps_only_its_own_data() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-placed");
    p.s.game_mode = 1;
    p.s.cmd.op = 4;
    let place = |p: &mut crate::blocks::probe::Probe, block: &str, data: &str, more: Vec<(&str, Nbt)>| {
        assert!(run(p, &format!("setblock 2 -60 2 {block}")));
        let data = vec![("block_entity_data", written(data))];
        p.s.placed_components([2, -60, 2], &stack(block, data.into_iter().chain(more).collect()), p.s.can_use_game_master_blocks());
        p.s.be_get([2, -60, 2]).expect("block data").clone()
    };
    let stick = "[{Slot:0b,id:\"minecraft:stick\",count:1}]";
    let chest =
        format!("{{id:\"minecraft:chest\",Items:{stick},CustomName:\"data\",lock:{{}},LootTable:\"minecraft:empty\"}}");
    let placed = place(&mut p, "chest", &chest, vec![("custom_name", Nbt::String("own".into()))]);
    assert!(crate::nbtio::list(placed.get("Items")).is_empty(), "{placed:?}");
    assert_eq!(placed.get("CustomName"), Some(&Nbt::String("own".into())));
    assert_eq!(placed.get("lock"), None);
    assert_eq!(placed.get("LootTable"), Some(&Nbt::String("minecraft:empty".into())));
    let hive = "{id:\"minecraft:beehive\",bees:[{entity_data:{id:\"minecraft:bee\"},ticks_in_hive:1,min_ticks_in_hive:2}],flower_pos:[I;1,2,3]}";
    let placed = place(&mut p, "beehive", hive, vec![]);
    assert!(crate::nbtio::list(placed.get("bees")).is_empty(), "{placed:?}");
    assert_eq!(placed.get("flower_pos"), Some(&Nbt::IntArray(vec![1, 2, 3])));
}

/// The client's own reader finds the end of every component the game sends: a stack that carries
/// one is framed as the game frames it, with nothing left after it.
#[test]
fn client_reader_frames_every_component() {
    use rc_proto::varint::write_varint;
    let (p, _dir) = crate::tests_g3f13::open("m07-client");
    let names = |registry: &str| p.s.life.items.data.registry(registry).unwrap().entries.clone();
    let components = names("minecraft:data_component_type");
    let reader = rc_packets::item::ItemCodec::new(&components, &names("minecraft:consume_effect_type"));
    let mut wrong = Vec::new();
    for c in answers().filter(|c| c[0] == "component" && c[3] == "ok") {
        let ty = components.iter().position(|n| n.strip_prefix("minecraft:") == Some(c[1])).expect("component");
        let value = unhex(c[5]);
        let mut sent = Vec::new();
        [1, 1, 1, 0, ty as i32].into_iter().for_each(|v| write_varint(&mut sent, v));
        sent.extend_from_slice(&value);
        let mut r = rc_proto::Reader::new(&sent);
        let read = reader.read_stack(&mut r);
        let held = read.as_ref().ok().and_then(|s| s.as_ref()?.component(ty as u16));
        if held != Some(&value[..]) || !r.is_empty() {
            wrong.push(format!("{} {}: {read:?}", c[1], c[4]));
        }
    }
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

/// Values nested in one another: as deep as the client reads, both ways, and refused past it
/// instead of exhausting the stack of the server that reads a hostile packet.
#[test]
fn nested_values_are_bounded() {
    let (p, _dir) = crate::tests_g3f13::open("m07-nested");
    let ids = p.s.life.codec.numbers(&p.s.life.items);
    let bundles = |levels: usize| {
        (0..levels).fold(Nbt::List(Vec::new()), |inner, _| {
            let bag = vec![
                ("id".to_owned(), Nbt::String("minecraft:bundle".into())),
                ("components".to_owned(), Nbt::Compound(vec![("minecraft:bundle_contents".to_owned(), inner)])),
            ];
            Nbt::List(vec![Nbt::Compound(bag)])
        })
    };
    let bytes = component_net::encode("bundle_contents", &bundles(16), &ids).expect("sent");
    let back = component_net::decode("bundle_contents", &bytes, &ids).expect("read");
    assert_eq!(tag_text(&back).matches("bundle_contents").count(), 16);

    let can_break =
        rc_commands::component_net::RegistryIds::id(&ids, "minecraft:data_component_type", "minecraft:can_break")
            .unwrap();
    let nested = |levels: usize| {
        // One test: no block, no state, no data, one exact component (itself), then the endings.
        let mut level = vec![1, 0, 0, 0, 1];
        rc_proto::varint::write_varint(&mut level, can_break);
        let mut b = level.repeat(levels);
        b.extend([1, 0, 0, 0, 0, 0]);
        b.resize(b.len() + levels, 0);
        b
    };
    assert!(component_net::decode("can_break", &nested(3), &ids).is_some());
    assert!(component_net::decode("can_break", &nested(100_000), &ids).is_none());
}

/// Contents of the block entity at `at`, as its data shows them.
fn contents(p: &crate::blocks::probe::Probe, at: [i32; 3], key: &str) -> Nbt {
    p.s.be_get(at).and_then(|b| b.get(key).cloned()).unwrap_or_else(|| panic!("no {key} at {at:?}"))
}

/// A container written by a command in another way than the game keeps it: the same item, thrown
/// in, pushed one by one or given whole, joins the stack that is there (a sorter used to stop).
#[test]
fn items_join_a_stack_written_by_a_command() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-hopper");
    let at = [2, -60, 2];
    let raw = "{Slot:3b,id:\"stick\",count:1b,components:{custom_name:{text:\"A\"},\"minecraft:damage\":5b,\
               \"minecraft:enchantments\":\"x\"}}";
    assert!(run(&mut p, &format!("setblock 2 -60 2 minecraft:hopper{{Items:[{raw}]}}")));
    let kept = |count: i32| {
        let c = "{\"minecraft:custom_name\":\"A\",\"minecraft:damage\":5}";
        written(&format!("[{{Slot:3b,id:\"minecraft:stick\",count:{count},components:{c}}}]"))
    };
    assert_eq!(contents(&p, at, "Items"), kept(1), "data get shows the game's form");

    // Slots 0 to 2 are filled so that only the stack of slot 3 can take the item.
    for i in 0..3 {
        assert!(run(&mut p, &format!("item replace block 2 -60 2 container.{i} with stone 64")));
    }
    assert!(run(&mut p, "item replace block 2 -60 2 container.4 with stone 64"));
    let counted = |p: &crate::blocks::probe::Probe| {
        let slots = p.s.slots(at);
        crate::nbtio::int(slots[3].as_ref().expect("the stick"), "count")
    };
    // Thrown in: the same components, written in the other order.
    let thrown = "summon item 2.5 -50 2.5 {Item:{id:\"minecraft:stick\",count:2,\
                  components:{\"minecraft:damage\":5,\"minecraft:custom_name\":\"A\"}}}";
    assert!(run(&mut p, thrown));
    let mut drops = std::mem::take(&mut p.s.life.drops);
    let d = drops.iter_mut().find(|d| d.stack.id == "minecraft:stick").expect("thrown item");
    assert!(p.s.hopper_add_item(at, d), "the item stays on the ground");
    assert_eq!(counted(&p), Some(3));
    let same = p.s.item_input("stick[damage=5,custom_name=\"A\"]", 4).expect("item");
    assert!(p.s.insert_one(&[at], &same.to_nbt(None), None), "refused from a dropper");
    assert_eq!(counted(&p), Some(4));
    assert_eq!(p.s.insert_stack(&[at], same, None), None, "refused whole");
    assert_eq!(counted(&p), Some(8));
    // Another item stays out.
    let other = p.s.item_input("stick[damage=6,custom_name=\"A\"]", 1).expect("item");
    assert!(!p.s.insert_one(&[at], &other.to_nbt(None), None));

    // A single stack too, and one put down with its contents in the item.
    let pot = [4, -60, 2];
    let item = "{id:\"minecraft:stick\",count:1b,components:{\"minecraft:custom_name\":{text:\"A\"}}}";
    assert!(run(&mut p, &format!("setblock 4 -60 2 minecraft:decorated_pot{{item:{item}}}")));
    let named = p.s.item_input("stick[custom_name=\"A\"]", 1).expect("item");
    assert!(p.s.insert_one(&[pot], &named.to_nbt(None), None));
    assert_eq!(contents(&p, pot, "item"), Stack { count: 2, ..named }.to_nbt(None));
    assert!(run(&mut p, "setblock 6 -60 2 minecraft:shulker_box"));
    let inside = "[{slot:1,item:{id:\"minecraft:stick\",count:1,components:{\"minecraft:max_stack_size\":64}}}]";
    p.s.placed_components([6, -60, 2], &stack("shulker_box", vec![("container", written(inside))]), p.s.can_use_game_master_blocks());
    let plain = written("[{Slot:1b,id:\"minecraft:stick\",count:1}]");
    assert_eq!(contents(&p, [6, -60, 2], "Items"), plain, "a value equal to the default stays in the way");
}

/// Entries of a contents list as the game reads them: the last one of a slot wins, one without a
/// slot goes to the first, one the game refuses or past the last slot is lost, the rest in order.
#[test]
fn contents_are_read_like_the_game() {
    let (_p, _dir) = crate::tests_g3f13::open("m07-contents");
    let read = |id: &str, items: &str| {
        let mut be = written(&format!("{{id:\"minecraft:{id}\",Items:{items}}}"));
        crate::loot::be::settle_stacks(&mut be);
        be.get("Items").cloned().unwrap()
    };
    let raw = "[{Slot:2b,id:\"minecraft:stone\",count:1},{id:\"minecraft:dirt\",count:3},\
               {Slot:2,id:\"minecraft:stick\"},{Slot:5b,id:\"minecraft:stone\",count:1},\
               {Slot:1b,id:\"minecraft:air\",count:1},{Slot:3b,count:1}]";
    let kept = "[{Slot:0b,id:\"minecraft:dirt\",count:3},{Slot:2b,id:\"minecraft:stick\",count:1}]";
    assert_eq!(read("hopper", raw), written(kept));
    // Anything else than a container keeps its data.
    assert_eq!(read("beacon", raw), written(raw));
}

/// A world saved by an earlier version, its firework star kept with its colours in an array: read
/// again, a new star joins it.
#[test]
fn contents_of_a_saved_chunk_take_the_game_form() {
    let (mut p, dir) = crate::tests_g3f13::open("m07-chunk");
    let at = [2, -60, 2];
    assert!(run(&mut p, "setblock 2 -60 2 minecraft:hopper"));
    let star = "{Slot:0b,id:\"minecraft:firework_star\",count:1,\
                components:{\"minecraft:firework_explosion\":{shape:\"star\",colors:[I;1,2]}}}";
    let be = p.s.be_get_mut(at).expect("hopper");
    crate::nbtio::set(be, "Items", written(&format!("[{star}]")));
    let data = p.s.data.clone();
    p.s.save(true);
    drop(p);
    let mut p = crate::tests_g3f13::reopen(&dir, data);
    let new = p.s.item_input("firework_star[firework_explosion={shape:star,colors:[1,2]}]", 1).expect("item");
    assert_eq!(p.s.slots(at)[0], Some(new.to_nbt(Some(0))));
    assert!(p.s.insert_one(&[at], &new.to_nbt(None), None));
    assert_eq!(contents(&p, at, "Items"), Nbt::List(vec![Stack { count: 2, ..new }.to_nbt(Some(0))]));
}

/// Lines of a sign written by a command, shown by `data get` as the game keeps them.
#[test]
fn sign_lines_take_the_game_form() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-lines");
    let text = "{messages:[{text:\"A\"},\"\",\"\",{text:\"B\",color:\"red\"}]}";
    let kept = "{messages:[\"A\",\"\",\"\",{text:\"B\",color:\"red\"}],color:\"black\",has_glowing_text:0b}";
    for (x, operator) in [(2, ""), (3, ",allow_op_features:1b")] {
        assert!(run(&mut p, &format!("setblock {x} -60 2 minecraft:oak_sign{{front_text:{text}{operator}}}")));
        let shown = contents(&p, [x, -60, 2], "front_text");
        assert!(crate::items::nbt_eq(&shown, &written(kept)), "{shown:?}");
    }
}

/// A face the game refuses whole (fewer than four lines) or that nobody wrote is blank, on screen
/// as in `data get`; the wax is always told.
#[test]
fn refused_or_absent_sign_faces_are_blank() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-faces");
    let face = |lines: &str| written(&format!("{{messages:{lines},color:\"black\",has_glowing_text:0b}}"));
    let blank = face("[\"\",\"\",\"\",\"\"]");
    let same = |p: &crate::blocks::probe::Probe, key: &str, want: &Nbt, what: &str| {
        let shown = p.s.data_of_block([2, -60, 2]).and_then(|b| b.get(key).cloned()).unwrap_or_else(|| panic!("{what}: no {key}"));
        assert!(crate::items::nbt_eq(&shown, want), "{what}: {key} is {shown:?}");
    };
    assert!(run(&mut p, "setblock 2 -60 2 minecraft:oak_sign"));
    for (key, want) in [("front_text", &blank), ("back_text", &blank), ("is_waxed", &Nbt::Byte(0))] {
        same(&p, key, want, "bare sign");
    }
    for refused in ["{messages:[\"a\"]}", "{messages:[\"a\",\"b\",\"c\"],color:\"red\"}", "{color:\"red\"}", "{}"] {
        assert!(run(&mut p, "setblock 2 -60 2 minecraft:stone"));
        assert!(run(&mut p, &format!("setblock 2 -60 2 minecraft:oak_sign{{front_text:{refused},is_waxed:1b}}")));
        assert!(crate::items::nbt_eq(&contents(&p, [2, -60, 2], "front_text"), &blank), "{refused} kept");
        assert!(crate::items::nbt_eq(&contents(&p, [2, -60, 2], "back_text"), &blank), "{refused}: no back");
        same(&p, "is_waxed", &Nbt::Byte(1), refused);
    }
    // One line too many: the first four stay, like the game.
    assert!(run(&mut p, "data modify block 2 -60 2 back_text.messages set value [\"a\",\"b\",\"c\",\"d\",\"e\"]"));
    same(&p, "back_text", &face("[\"a\",\"b\",\"c\",\"d\"]"), "five lines");
    assert!(run(&mut p, "data modify block 2 -60 2 back_text.messages set value [\"a\"]"));
    same(&p, "back_text", &blank, "one line");
}

/// A sign is read with the registries before its lines are resolved: one line the game cannot read
/// blanks the whole face, in the filtered lines it only loses them, and an unknown entity, item or
/// dialog leaves the style alone. Answers of the real game: `sign_text_front` in the table.
#[test]
fn a_sign_face_with_an_unreadable_line_is_blank() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-bad-lines");
    let face = |lines: &str| written(&format!("{{messages:{lines},color:\"black\",has_glowing_text:0b}}"));
    let blank = face("[\"\",\"\",\"\",\"\"]");
    let plain = face("[\"a\",\"\",\"\",\"\"]");
    // Lost alone when it is a child: the line itself still reads.
    let childless = face("[\"a\",\"b\",\"\",\"\"]");
    let bad = "{selector:\"@e[bad]\"}";
    let entity = "hover_event:{action:\"show_entity\",id:\"minecraft:nope\",uuid:\"00000000-0000-0000-0000-000000000001\"}";
    let cases = [
        (format!("messages:[\"a\",{bad},\"\",\"\"]"), &blank),
        (format!("messages:[\"a\",{{text:\"b\",extra:[{bad}]}},\"\",\"\"]"), &childless),
        (format!("messages:[\"a\",\"\",\"\",\"\"],filtered_messages:[\"f\",{bad},\"\",\"\"]"), &plain),
        (format!("messages:[{{text:\"a\",{entity}}},\"\",\"\",\"\"]"), &plain),
        ("messages:[{text:\"a\",hover_event:{action:\"show_item\",id:\"minecraft:nope\"}},\"\",\"\",\"\"]".into(), &plain),
        ("messages:[{text:\"a\",click_event:{action:\"show_dialog\",dialog:\"minecraft:nope\"}},\"\",\"\",\"\"]".into(), &plain),
    ];
    for (text, want) in &cases {
        for operator in ["", ",allow_op_features:1b"] {
            for key in ["front_text", "back_text"] {
                assert!(run(&mut p, "setblock 2 -60 2 minecraft:stone"));
                assert!(run(&mut p, &format!("setblock 2 -60 2 minecraft:oak_sign{{{key}:{{{text}}}{operator}}}")));
                let shown = contents(&p, [2, -60, 2], key);
                assert!(crate::items::nbt_eq(&shown, want), "{key} {text}{operator}: {shown:?}");
            }
        }
    }
}

/// Right to operator features: the low byte tells (256 is no), and only a sign that has it saves it.
#[test]
fn operator_features_of_a_sign_are_a_low_byte() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-operator");
    for c in ["scoreboard objectives add o dummy", "scoreboard players set #a o 7"] {
        assert!(run(&mut p, c), "{c}");
    }
    let score = "{score:{name:\"#a\",objective:\"o\"}}";
    for (given, kept) in [("0b", false), ("256", false), ("257", true), ("1b", true)] {
        assert!(run(&mut p, "setblock 2 -60 2 minecraft:stone"));
        let faces = format!("front_text:{{messages:[{score},\"\",\"\",\"\"]}}");
        assert!(run(&mut p, &format!("setblock 2 -60 2 minecraft:oak_sign{{allow_op_features:{given},{faces}}}")));
        let be = p.s.be_get([2, -60, 2]).expect("sign");
        assert_eq!(be.get("allow_op_features"), kept.then_some(&Nbt::Byte(1)), "{given}");
        let line = if kept { Nbt::String("7".into()) } else { written(score) };
        let lines = be.get("front_text").and_then(|f| f.get("messages")).expect("lines");
        assert_eq!(crate::nbtio::list(Some(lines))[0], line, "{given}");
    }
}

/// Dye and ink change one field of a face, its filtered lines stay; lines rewritten by a hand
/// replace them.
#[test]
fn dye_and_ink_keep_the_filtered_lines() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-filtered");
    let at = [2, -60, 2];
    let text = "{messages:[\"a\",\"\",\"\",\"\"],filtered_messages:[\"f\",\"\",\"\",\"\"]}";
    assert!(run(&mut p, &format!("setblock 2 -60 2 minecraft:oak_sign{{front_text:{text},back_text:{text}}}")));
    let filtered = written("[\"f\",\"\",\"\",\"\"]");
    for item in ["red_dye", "glow_ink_sac"] {
        p.s.slots[36] = Some(stack(item, vec![]));
        assert!(p.s.sign_use_item(at, 36), "{item}");
    }
    let be = p.s.be_get(at).expect("sign");
    let faces = ["front_text", "back_text"].map(|k| be.get(k).expect("face"));
    let used = faces.iter().find(|f| f.get("color").and_then(Nbt::as_str) == Some("red")).expect("no face dyed");
    assert_eq!(used.get("has_glowing_text"), Some(&Nbt::Byte(1)));
    assert_eq!(used.get("filtered_messages"), Some(&filtered));
    write_by_hand(&mut p, at);
    assert_eq!(contents(&p, at, "front_text").get("filtered_messages"), None);
}

/// Three lines written on the front of the sign at `at` by the player's editor.
fn write_by_hand(p: &mut crate::blocks::probe::Probe, at: [i32; 3]) {
    p.s.life.sign_editors.insert(at, p.s.uuid);
    let lines = ["one".to_owned(), "two".to_owned(), String::new(), "four".to_owned()];
    let mut sent = Vec::new();
    let pos = rc_proto::BlockPos::new(at[0], at[1], at[2]);
    rc_packets::special::write_sign_update(&mut sent, pos, &lines, true);
    let id = p.s.peer.ids().sign_update;
    assert!(p.s.solo_packet(id, &mut rc_proto::Reader::new(&sent)));
}

/// A sign placed, written or waxed by hand holds fewer fields than one written by a command; the
/// game saves the same for both, so the commands that compare signs see no difference.
#[test]
fn signs_written_by_hand_and_by_command_compare_equal() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-same-signs");
    let sign = "minecraft:oak_sign";
    let blocks = "execute if blocks 2 -60 2 2 -60 2 4 -60 2 all";
    assert!(run(&mut p, &format!("setblock 2 -60 2 {sign}")));
    assert!(!run(&mut p, &format!("setblock 2 -60 2 {sign}{{}}")), "a bare sign has nothing to change");
    assert!(run(&mut p, "setblock 2 -60 2 minecraft:stone"));
    for (step, waxed) in [("bare", false), ("written", false), ("waxed", true)] {
        match step {
            "bare" => assert!(run(&mut p, &format!("setblock 2 -60 2 {sign}"))),
            "written" => write_by_hand(&mut p, [2, -60, 2]),
            _ => {
                p.s.slots[36] = Some(stack("honeycomb", vec![]));
                assert!(p.s.sign_use_item([2, -60, 2], 36));
            }
        }
        assert!(run(&mut p, "clone 2 -60 2 2 -60 2 4 -60 2"), "{step}");
        assert!(run(&mut p, blocks), "{step}: the copy differs");
        assert_eq!(run(&mut p, &format!("execute if block 2 -60 2 {sign}{{is_waxed:0b}}")), !waxed, "{step}");
        assert_eq!(run(&mut p, &format!("execute if block 2 -60 2 {sign}{{is_waxed:1b}}")), waxed, "{step}");
        let nbt = "back_text:{color:\"black\"}";
        assert!(run(&mut p, &format!("execute if block 2 -60 2 {sign}{{{nbt}}}")), "{step}: no back");
        let check = format!(
            "execute positioned 2 -60 2 if predicate {{type:\"minecraft:location_check\",\
             predicate:{{block:{{nbt:{{{nbt}}}}}}}}}"
        );
        assert!(run(&mut p, &check), "{step}: no back in a predicate");
    }
    // The written sign is emptied once, then nothing is left to change.
    assert!(run(&mut p, &format!("setblock 2 -60 2 {sign}{{}}")));
    assert!(!run(&mut p, &format!("setblock 2 -60 2 {sign}{{}}")));
    assert!(!run(&mut p, blocks), "an empty sign is not the written one");
}

/// Waxed with a honeycomb or put down from a waxed item, a sign still shows its two faces.
#[test]
fn a_waxed_sign_shows_both_faces() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-waxed");
    let blank = written("{messages:[\"\",\"\",\"\",\"\"],color:\"black\",has_glowing_text:0b}");
    for (x, by_hand) in [(2, true), (3, false)] {
        let at = [x, -60, 2];
        assert!(run(&mut p, &format!("setblock {x} -60 2 minecraft:oak_sign")));
        if by_hand {
            write_by_hand(&mut p, at);
            p.s.slots[36] = Some(stack("honeycomb", vec![]));
            assert!(p.s.sign_use_item(at, 36));
        } else {
            p.s.placed_components(at, &stack("oak_sign", vec![("waxed", written("{}"))]), p.s.can_use_game_master_blocks());
        }
        assert!(run(&mut p, &format!("data get block {x} -60 2 back_text")), "no back, by hand: {by_hand}");
        for data in [p.s.data_of_block(at).unwrap(), p.s.block_data_view(at).unwrap().into_owned()] {
            assert!(crate::items::nbt_eq(data.get("back_text").expect("back"), &blank), "{data:?}");
            assert!(data.get("front_text").is_some(), "{data:?}");
            assert_eq!(data.get("is_waxed"), Some(&Nbt::Byte(1)));
        }
    }
    // Only the low byte of the wax counts; the glow of a face is any number but zero.
    let face = "{messages:[\"\",\"\",\"\",\"\"],has_glowing_text:256}";
    assert!(run(&mut p, &format!("setblock 4 -60 2 minecraft:oak_sign{{is_waxed:256,front_text:{face}}}")));
    assert_eq!(contents(&p, [4, -60, 2], "is_waxed"), Nbt::Byte(0));
    assert_eq!(contents(&p, [4, -60, 2], "front_text").get("has_glowing_text"), Some(&Nbt::Byte(1)));
}

/// The item filter of a function written in a command: its bounds are numbers of any type, and all
/// of its predicate counts (its components and partial predicates used to be let through).
#[test]
fn item_filters_test_the_whole_predicate() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-filter");
    let held = 36 + p.s.held as usize;
    let of = |id: &str, component: &str, value: &str| stack(id, vec![(component, written(value))]);
    let sharp = |level: i32| of("iron_sword", "enchantments", &format!("{{\"minecraft:sharpness\":{level}}}"));
    let sticks = |count: i32| Stack { count, ..stack("stick", vec![]) };
    let two = of("iron_sword", "enchantments", "{\"minecraft:sharpness\":5,\"minecraft:unbreaking\":1}");
    let level = |bounds: &str| {
        let asked = format!("{{enchantments:\"minecraft:sharpness\",levels:{bounds}}}");
        format!("{{predicates:{{\"minecraft:enchantments\":[{asked}]}}}}")
    };
    let either = "{predicates:{\"minecraft:enchantments\":[{enchantments:[\"minecraft:sharpness\",\
                  \"minecraft:unbreaking\"],levels:1b}]}}";
    let (new, worn) = (stack("iron_sword", vec![]), of("iron_sword", "damage", "5"));
    let undamaged = "{predicates:{\"minecraft:damage\":{damage:0b}}}".to_owned();
    for (filter, yes, no) in [
        ("{count:1b}".to_owned(), sticks(1), sticks(64)),
        ("{count:{max:1b}}".to_owned(), sticks(1), sticks(64)),
        ("{count:{min:2.5}}".to_owned(), sticks(2), sticks(1)),
        (level("1b"), sharp(1), sharp(3)),
        (level("{max:1b}"), sharp(1), sharp(3)),
        (level("{min:2.5}"), sharp(2), sharp(1)),
        (either.to_owned(), two, sharp(3)),
        (undamaged, new.clone(), worn.clone()),
        ("{components:{\"minecraft:damage\":5}}".to_owned(), worn, new.clone()),
        ("{predicates:{\"minecraft:enchantments\":[{}]}}".to_owned(), sharp(1), new.clone()),
        ("{items:\"stick\"}".to_owned(), sticks(1), new),
    ] {
        for (s, pass) in [(yes, true), (no, false)] {
            p.s.slots[held] = Some(s.clone());
            let c = format!(
                "item modify entity @a weapon.mainhand {{type:\"minecraft:filtered\",item_filter:{filter},\
                 on_pass:{{type:\"minecraft:set_custom_data\",tag:{{pass:1b}}}},\
                 on_fail:{{type:\"minecraft:set_custom_data\",tag:{{pass:0b}}}}}}"
            );
            assert!(run(&mut p, &c), "{c}");
            let components = p.s.slots[held].as_ref().and_then(|s| s.components.as_ref());
            let marked = components.and_then(|c| c.get("minecraft:custom_data")?.get("pass"));
            assert_eq!(marked, Some(&Nbt::Byte(i8::from(pass))), "{filter} on {s:?}");
        }
    }
}

/// Flags and whole numbers of a function or a condition written in a command, of any number type.
#[test]
fn inline_functions_read_every_number_type() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-inline");
    let held = 36 + p.s.held as usize;
    let modify = "item modify entity @a weapon.mainhand";
    for (add, count) in [("1", 7), ("0", 5), ("256", 7), ("0.5", 7), ("1b", 7), ("0b", 5)] {
        p.s.slots[held] = Some(Stack { count: 2, ..stack("stick", vec![]) });
        assert!(run(&mut p, &format!("{modify} {{type:\"minecraft:set_count\",count:5,add:{add}}}")));
        assert_eq!(p.s.slots[held].as_ref().map(|s| s.count), Some(count), "add:{add}");
    }
    p.s.slots[held] = Some(stack("firework_rocket", vec![]));
    assert!(run(&mut p, &format!("{modify} {{type:\"minecraft:set_fireworks\",flight_duration:1b}}")));
    let flight = crate::items::effective_component(p.s.slots[held].as_ref().unwrap(), "minecraft:fireworks");
    assert_eq!(flight.as_ref().map(crate::items::flight_duration), Some(1));

    // One block up from the stone, and a time taken by its period.
    assert!(run(&mut p, "setblock 2 -58 2 minecraft:stone"));
    let up = |offset: &str| {
        format!(
            "execute positioned 2 -59 2 if predicate {{type:\"minecraft:location_check\",{offset}\
             predicate:{{block:{{blocks:\"minecraft:stone\"}}}}}}"
        )
    };
    assert!(!run(&mut p, &up("")));
    for one in ["1", "1b", "1.9"] {
        assert!(run(&mut p, &up(&format!("offsetY:{one},"))), "offsetY:{one}");
    }
    let time = "execute if predicate {type:\"minecraft:time_check\",clock:\"minecraft:overworld\",period:1b,value:0}";
    assert!(run(&mut p, "time set 1001"));
    assert!(run(&mut p, time), "period:1b");
}

/// Numbers of a table written in a command as bytes: `0b` and `1b` come as flags, and count as the
/// numbers they are in the weights, chances, places in a list and values by level.
#[test]
fn bytes_of_an_inline_table_are_numbers() {
    use crate::loot::{Ctx, Loot};
    use serde_json::json;
    let (mut p, _dir) = crate::tests_g3f13::open("m07-bytes");
    {
        let no_tag = |_: &str, _: &str| false;
        let loot = Loot { pack: &p.s.life.pack, items: &p.s.life.items, block_tag: &no_tag };
        let tool = stack("diamond_pickaxe", vec![("enchantments", written("{\"minecraft:fortune\":1}"))]);
        let ctx = Ctx { tool: Some(Some(&tool)), luck: 1.0, ..Default::default() };
        let rng = &mut crate::mobs::jrand::JRand::new(7);
        let entry = |name: &str, key: &str, n: serde_json::Value| {
            json!({"type": "minecraft:item", "name": name, key: n})
        };
        let mut drawn = |a, b| {
            let table = json!({"pools": [{"rolls": 60, "entries": [a, b]}]});
            loot.run(&table, &ctx, rng).iter().any(|s| s.id == "minecraft:dirt")
        };
        assert!(!drawn(entry("minecraft:dirt", "weight", json!(false)), entry("minecraft:stone", "weight", json!(1))));
        // One of luck: the quality is the whole weight of an entry that has none.
        let mut lucky = entry("minecraft:dirt", "quality", json!(true));
        lucky["weight"] = json!(0);
        assert!(drawn(lucky, entry("minecraft:stone", "weight", json!(1))));
        let list = json!({"type": "minecraft:weighted_list", "distribution": [
            {"data": 9, "weight": false}, {"data": 3, "weight": true}]});
        assert_eq!(loot.int(&list, &ctx, rng), 3);
        let bonus = |chances| json!({"type": "minecraft:table_bonus", "enchantment": "minecraft:fortune", "chances": chances});
        assert!(loot.cond(&bonus(json!([false, true, 0.0])), &ctx, rng));
        assert!(!loot.cond(&bonus(json!([true, false, 1.0])), &ctx, rng));
        let chance = json!({"type": "minecraft:random_chance_with_enchanted_bonus", "enchantment": "minecraft:looting",
            "unenchanted_chance": true, "enchanted_chance": 0.0});
        assert!(loot.cond(&chance, &ctx, rng));
    }
    let value = |v| crate::projectiles::ench::level_value(&v, 3);
    assert_eq!(value(json!(true)), 1.0);
    assert_eq!(value(json!({"type": "minecraft:linear", "base": true, "per_level_above_first": true})), 3.0);
    assert_eq!(value(json!({"type": "minecraft:lookup", "values": [5, 5, true], "fallback": 0})), 1.0);

    let held = 36 + p.s.held as usize;
    let modify = "item modify entity @a weapon.mainhand";
    p.s.slots[held] = Some(stack("stick", vec![("lore", written("[\"x\",\"y\"]"))]));
    assert!(run(&mut p, &format!("{modify} {{type:\"minecraft:set_lore\",lore:[\"a\"],mode:\"insert\",offset:1b}}")));
    let lore = crate::items::effective_component(p.s.slots[held].as_ref().unwrap(), "minecraft:lore");
    assert_eq!(lore, Some(written("[\"x\",\"a\",\"y\"]")));

    // A lone bound written as a real is cut to an int, like the ends of a range.
    for c in ["scoreboard objectives add o dummy", "scoreboard players set @a o 5"] {
        assert!(run(&mut p, c), "{c}");
    }
    let scored = |range: &str| {
        format!("execute as @a if predicate {{type:\"minecraft:entity_scores\",entity:\"this\",scores:{{o:{range}}}}}")
    };
    for (range, met) in [("5", true), ("5b", true), ("5.9", true), ("4.9", false), ("{max:5.9}", true)] {
        assert_eq!(run(&mut p, &scored(range)), met, "{range}");
    }
    assert!(run(&mut p, "scoreboard players set @a o 1"));
    assert!(run(&mut p, &scored("1b")));
}

/// Bounds and flags of a partial predicate read as the game reads them, whatever the number type:
/// `{damage:0b}` asks for 0 (it was a boolean, so no bound: `clear` took every tool), an int is a
/// flag, a real bound is cut to an int.
#[test]
fn partial_predicates_read_every_number_type() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-numbers");
    let of = |id: &str, component: &str, value: &str| stack(id, vec![(component, written(value))]);
    let (new, worn) = (stack("iron_pickaxe", vec![]), of("iron_pickaxe", "damage", "5"));
    let sharp = |level: i32| of("iron_sword", "enchantments", &format!("{{\"minecraft:sharpness\":{level}}}"));
    let (empty, full) = (
        stack("shulker_box", vec![]),
        of("shulker_box", "container", "[{slot:0,item:{id:\"minecraft:stick\",count:2}}]"),
    );
    let star = |twinkle: &str| of("firework_star", "firework_explosion", &format!("{{shape:\"star\"{twinkle}}}"));
    let (plain, twinkling) = (star(""), star(",has_twinkle:1b"));
    let rocket = |flight: i32| of("firework_rocket", "fireworks", &format!("{{flight_duration:{flight}b}}"));
    let armor = |amount: &str| {
        let list = format!("[{{type:\"minecraft:armor\",id:\"a:b\",amount:{amount},operation:\"add_value\"}}]");
        of("stick", "attribute_modifiers", &list)
    };
    let amount = "attribute_modifiers~{modifiers:{contains:[{amount:1b}]}}";
    for (pred, yes, no) in [
        ("damage~{damage:0b}", &new, &worn),
        ("damage~{damage:{max:1b}}", &new, &worn),
        ("damage~{damage:{min:1b}}", &worn, &new),
        ("damage~{damage:{min:5.9}}", &worn, &new),
        ("enchantments~[{enchantments:\"sharpness\",levels:1b}]", &sharp(1), &sharp(3)),
        ("enchantments~[{levels:{max:1b}}]", &sharp(1), &sharp(3)),
        ("container~{items:{size:0b}}", &empty, &full),
        ("container~{items:{size:1b}}", &full, &empty),
        ("container~{items:{contains:[{count:{min:1b}}]}}", &full, &empty),
        ("firework_explosion~{has_twinkle:1}", &twinkling, &plain),
        ("firework_explosion~{has_twinkle:0}", &plain, &twinkling),
        ("fireworks~{flight_duration:1b}", &rocket(1), &rocket(3)),
        (amount, &armor("1.0d"), &armor("2.0d")),
    ] {
        let test = |s: &Stack| p.s.item_pred_test(&ItemPred::parse(&format!("*[{pred}]")), s);
        assert!(test(yes), "{pred} refused {yes:?}");
        assert!(!test(no), "{pred} took {no:?}");
    }
    // A count nested in the contents: the box holds two sticks, not one.
    let one = ItemPred::parse("*[container~{items:{contains:[{count:1b}]}}]");
    assert!(!p.s.item_pred_test(&one, &full), "a nested count was no bound");
    // The same in a predicate and a function written in a command.
    p.s.slots[36 + p.s.held as usize] = Some(Stack { count: 64, ..stack("stick", vec![]) });
    let holds = |count: &str| {
        format!(
            "execute as @a if predicate {{condition:\"minecraft:entity_properties\",entity:\"this\",\
             predicate:{{\"minecraft:equipment\":{{mainhand:{{count:{count}}}}}}}}}"
        )
    };
    assert!(run(&mut p, &holds("64b")));
    assert!(!run(&mut p, &holds("1b")), "count:1b took a stack of 64");
    assert!(!run(&mut p, &holds("{max:1b}")), "max:1b took a stack of 64");
    assert!(run(&mut p, "item modify entity @a weapon.mainhand {type:\"minecraft:set_count\",count:1b}"));
    assert!(run(&mut p, &holds("1b")), "set_count to 1b");
}

/// The same item whose components come in another order is the same: not added twice to a creative
/// inventory, given without a surplus on the ground, still wanted by an allay that carries one.
#[test]
fn components_in_another_order_are_the_same_item() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-order");
    let mut sides = vec![("custom_name", written("\"A\"")), ("lore", written("[\"B\"]"))];
    let one = stack("potion", sides.clone());
    sides.reverse();
    let other = stack("potion", sides);
    assert_ne!(one.components, other.components, "the two orders are gone, nothing is tested");
    let clear = |p: &mut crate::blocks::probe::Probe| p.s.slots.iter_mut().for_each(|s| *s = None);
    let held = |p: &crate::blocks::probe::Probe| p.s.slots.iter().flatten().count();
    p.s.game_mode = 1;
    clear(&mut p);
    p.s.slots[20] = Some(one.clone());
    p.s.filled_result(36, other.clone(), true);
    let mut wrong = Vec::new();
    if held(&p) != 1 {
        wrong.push("filled by a block");
    }
    clear(&mut p);
    p.s.slots[20] = Some(one.clone());
    crate::mobs::surface::mooshroom::fill_held(&mut p.s, 36, other.clone(), true);
    if held(&p) != 1 {
        wrong.push("filled by an animal");
    }

    // Whatever order the command gives its components in, one of the two is another one.
    p.s.game_mode = 0;
    for kept in [&one, &other] {
        clear(&mut p);
        p.s.life.drops.clear();
        p.s.slots[36] = Some(Stack { id: "minecraft:stick".into(), ..kept.clone() });
        assert!(run(&mut p, "give @a stick[custom_name=\"A\",lore=[\"B\"]] 3"));
        assert_eq!(p.s.slots[36].as_ref().map(|s| s.count), Some(4));
        if p.s.life.drops.iter().any(|d| d.pickup_delay != 32767) {
            wrong.push("given twice");
        }
    }

    assert!(run(&mut p, "summon minecraft:allay 2.5 -60 2.5 {NoAI:1b}"));
    p.s.life.drops.clear();
    let sticks = |s: &Stack| Stack { id: "minecraft:stick".into(), ..s.clone() };
    p.s.spawn_item([3.5, -60.0, 2.5], [0.0; 3], sticks(&other), 0);
    let carried = sticks(&one);
    let is_allay = |m: &crate::mobs::mob::Mob| m.kind == crate::mobs::species::Kind::Allay;
    let m = p.s.mobs.list.iter_mut().find(|m| is_allay(m)).expect("allay");
    m.equipment[0] = Some(stack("stick", vec![]));
    m.bm.inventory = Some(carried);
    let m = p.s.mobs.list.iter().find(|m| is_allay(m)).expect("allay");
    if crate::mobs::brainy::allay::wanted_item(&p.s, m).is_none() {
        wrong.push("refused by the allay");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A map of a creative packet with very many keys, twice the same one: read in one go, the first
/// value kept.
#[test]
fn a_map_of_very_many_keys_keeps_the_first_of_two() {
    let names = (0..200_000).map(|i| (format!("k{}", i % 100_000), Nbt::String(i.to_string())));
    let read = component("block_state", &Nbt::Compound(names.collect()), None).expect("saved component");
    let Some(Nbt::Compound(kept)) = read.value else { panic!("lost") };
    assert_eq!(kept.len(), 100_000);
    assert_eq!(kept[5], ("k5".to_owned(), Nbt::String("5".into())));
    assert!(read.error.is_some_and(|e| e.contains("Duplicate entry for key")));
}

/// Two maps of very many keys are compared by key, in any order (each key used to be looked for
/// among all the others).
#[test]
fn maps_of_very_many_keys_are_compared_by_key() {
    let map = |keys: &mut dyn Iterator<Item = i32>| {
        Nbt::Compound(keys.map(|i| (format!("k{i}"), Nbt::Int(i))).collect())
    };
    let all = map(&mut (0..100_000));
    assert!(crate::items::nbt_eq(&all, &map(&mut (0..100_000).rev())));
    assert!(!crate::items::nbt_eq(&all, &map(&mut (1..100_001).rev())), "one key differs");
    assert!(!crate::items::nbt_eq(&all, &map(&mut (0..99_999))), "one key less");
}

/// Children and arguments of a text: one level each, up to the hundredth (a list used to count
/// for one more, half as deep).
#[test]
fn texts_are_resolved_a_hundred_levels_deep() {
    let (mut p, _dir) = crate::tests_g3f13::open("m07-levels");
    assert!(run(&mut p, "scoreboard objectives add o dummy"));
    assert!(run(&mut p, "scoreboard players set #a o 7"));
    let src = p.s.server_source();
    let score = written("{score:{name:\"#a\",objective:\"o\"}}");
    for key in ["extra", "with"] {
        for (levels, resolved) in [(100, true), (101, false)] {
            let text = (0..levels).fold(score.clone(), |inner, _| {
                let own = if key == "with" { "translate" } else { "text" };
                Nbt::Compound(vec![(own.into(), Nbt::String("%s".into())), (key.into(), Nbt::List(vec![inner]))])
            });
            let done = p.s.resolve_component(&src, &text, None, 0).unwrap_or_else(|_| panic!("refused"));
            let mut at = &done;
            while let Some(Nbt::List(l)) = at.get(key) {
                at = &l[0];
            }
            assert_eq!(*at != score, resolved, "{key}, {levels} levels: {at:?}");
        }
    }
    // The first text of a list carries the others: it stays at the level of the list.
    let text = Nbt::List(vec![score.clone(), score.clone()]);
    let Ok(Nbt::List(l)) = p.s.resolve_component(&src, &text, None, 100) else { panic!("refused") };
    assert_ne!(l[0], score);
    assert_eq!(l[1], score);
}
