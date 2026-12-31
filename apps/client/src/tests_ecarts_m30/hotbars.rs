//! Items of the texts and of the server dialogs: their components read from the saved form.

use super::*;
use rc_proto::varint::write_varint;

use crate::creative::Received;
use crate::tooltips::test_fixture::TooltipWorld;

fn nbt(json: &str) -> Nbt {
    crate::dialog::json_to_nbt(&serde_json::from_str(json).expect("JSON"))
}

fn received(world: &TooltipWorld) -> Received {
    let mut rec = Received::default();
    let entries = |names: &[&str]| names.iter().map(|n| (format!("minecraft:{n}"), None)).collect::<Vec<_>>();
    let enchantments: Vec<_> = world.enchantments.iter().map(|n| (n.clone(), None)).collect();
    rec.registry("minecraft:enchantment", &enchantments);
    rec.registry("minecraft:trim_material", &entries(&["iron", "gold"]));
    rec.registry("minecraft:trim_pattern", &entries(&["sentry", "dune", "coast"]));
    rec.registry("minecraft:jukebox_song", &entries(&["13", "cat"]));
    rec
}

fn text(s: &str) -> Vec<u8> {
    let mut w = Vec::new();
    rc_proto::nbt::write(&mut w, Some(&Nbt::String(s.to_owned())));
    w
}

fn string(s: &str) -> Vec<u8> {
    let mut w = Vec::new();
    rc_proto::write_str(&mut w, s);
    w
}

/// The stack as the network writes it, read back by the decoder of the received stacks.
fn decoded(world: &TooltipWorld, s: &ItemStack) -> Option<ItemStack> {
    let names = |r: &str| world.data.registry(r).expect("registry").entries.clone();
    let codec = rc_packets::item::ItemCodec::new(
        &names("minecraft:data_component_type"),
        &names("minecraft:consume_effect_type"),
    );
    let mut w = Vec::new();
    for v in [s.count, s.item, s.added.len() as i32, s.removed.len() as i32] {
        write_varint(&mut w, v);
    }
    for (ty, b) in &s.added {
        write_varint(&mut w, i32::from(*ty));
        w.extend_from_slice(b);
    }
    for ty in &s.removed {
        write_varint(&mut w, i32::from(*ty));
    }
    let mut r = Reader::new(&w);
    let read = codec.read_stack(&mut r).expect("readable stack");
    assert!(r.rest().is_empty(), "{} bytes too many", r.rest().len());
    read
}

/// Each component of an item shown in a text gives the bytes a server sends for it, with or without
/// `minecraft:` in the names; before, only the name and the description of the item were read.
#[test]
fn shown_components_give_the_network_bytes() {
    let world = TooltipWorld::new();
    let rec = received(&world);
    let f = |x: f32| x.to_be_bytes().to_vec();
    let attribute = world.data.registry_id("minecraft:attribute", "minecraft:attack_damage").expect("attribute") as u8;
    let speed = world.data.registry_id("minecraft:mob_effect", "minecraft:speed").expect("effect") as u8;
    let arrow = world.data.registry_id("minecraft:item", "minecraft:arrow").expect("item") as i32;
    let component = |n: &str| world.ids.of(&format!("minecraft:{n}")).expect("component") as u8;
    let predicate = |n: &str| {
        world.data.registry_id("minecraft:data_component_predicate_type", &format!("minecraft:{n}")).expect("kind") as u8
    };
    let arrow = |count: u8| {
        let mut w = Vec::new();
        write_varint(&mut w, arrow);
        [w, vec![count, 0, 0]].concat()
    };
    let block = |name: &str| {
        let mut w = Vec::new();
        write_varint(&mut w, world.data.registry_id("minecraft:block", name).expect("block") as i32);
        w
    };
    let id = 0x0123_4567_89ab_cdef_0011_2233_4455_6677_u128;
    let cases: Vec<(&str, &str, Vec<u8>)> = vec![
        ("enchantments", r#"{"mending":1,"minecraft:sharpness":5}"#, vec![2, 2, 1, 0, 5]),
        ("damage", "17", vec![17]),
        ("lore", r#"["One","Two"]"#, [vec![2], text("One"), text("Two")].concat()),
        ("item_model", r#""x:crown""#, string("x:crown")),
        ("tooltip_style", r#""gold""#, string("minecraft:gold")),
        ("trim", r#"{"material":"minecraft:gold","pattern":"coast"}"#, vec![2, 3]),
        ("dyed_color", "1193046", vec![0, 0x12, 0x34, 0x56]),
        ("dyed_color", "[1.0,0.5,0.0]", vec![0xff, 0xff, 0x7f, 0]),
        ("base_color", r#""red""#, vec![14]),
        (
            "custom_model_data",
            r#"{"floats":[1.5],"flags":[true,false],"strings":["a"],"colors":[255]}"#,
            [vec![1], f(1.5), vec![2, 1, 0, 1, 1, b'a', 1, 0, 0, 0, 255]].concat(),
        ),
        (
            "attribute_modifiers",
            r#"[{"type":"attack_damage","id":"x:y","amount":7.5,"operation":"add_value","slot":"mainhand"},
                {"type":"minecraft:attack_damage","id":"z","amount":2,"operation":"add_multiplied_total",
                 "display":{"type":"override","value":"T"}}]"#,
            [
                vec![2, attribute],
                string("x:y"),
                7.5f64.to_be_bytes().to_vec(),
                vec![0, 1, 0, attribute],
                string("minecraft:z"),
                2f64.to_be_bytes().to_vec(),
                vec![2, 0, 2],
                text("T"),
            ]
            .concat(),
        ),
        // Names alone, then a whole profile and its skin. The game reads its id as four integers.
        ("profile", r#""Alex""#, [vec![0, 1], string("Alex"), vec![0, 0, 0, 0, 0, 0]].concat()),
        (
            "profile",
            r#"{"name":"Alex","id":[19088743,-1985229329,1122867,1146447479],"model":"slim","texture":"skins/a",
                "properties":[{"name":"textures","value":"e30=","signature":"s"}]}"#,
            [
                vec![1],
                id.to_be_bytes().to_vec(),
                string("Alex"),
                vec![1],
                string("textures"),
                string("e30="),
                vec![1],
                string("s"),
                vec![1],
                string("minecraft:skins/a"),
                vec![0, 0, 1, 1],
            ]
            .concat(),
        ),
        (
            "potion_contents",
            r#"{"custom_color":255,"custom_effects":[{"id":"speed","duration":40,"amplifier":1,"show_particles":false}],
                "custom_name":"n"}"#,
            [vec![0, 1, 0, 0, 0, 255, 1, speed, 1, 40, 0, 0, 0, 0, 1], string("n")].concat(),
        ),
        (
            "fireworks",
            r#"{"flight_duration":2,"explosions":[{"shape":"star","colors":[1,2],"has_twinkle":true}]}"#,
            vec![2, 1, 2, 2, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 1],
        ),
        (
            "written_book_content",
            r#"{"title":{"raw":"T","filtered":"F"},"author":"A","pages":["P"],"resolved":true}"#,
            [string("T"), vec![1], string("F"), string("A"), vec![0, 1], text("P"), vec![0, 1]].concat(),
        ),
        (
            "lodestone_tracker",
            r#"{"target":{"dimension":"the_nether","pos":[1,-2,3]},"tracked":false}"#,
            [vec![1], string("minecraft:the_nether"), (1i64 << 38 | 3 << 12 | 0xffe).to_be_bytes().to_vec(), vec![0]]
                .concat(),
        ),
        (
            "bundle_contents",
            r#"[{"id":"arrow","count":3},{"id":"minecraft:arrow"}]"#,
            [vec![2], arrow(3), arrow(1)].concat(),
        ),
        (
            "container",
            r#"[{"slot":2,"item":{"id":"arrow","count":9}},{"slot":0,"item":{"id":"arrow"}}]"#,
            [vec![3, 1], arrow(1), vec![0, 1], arrow(9)].concat(),
        ),
        // A predicate alone, then a list: blocks, state, block data, components.
        ("can_break", r##"{"blocks":"#logs"}"##, [vec![1, 1, 0], string("minecraft:logs"), vec![0, 0, 0, 0]].concat()),
        (
            "can_place_on",
            r#"[{"blocks":["stone","minecraft:dirt"],"state":{"age":{"min":"2"},"lit":"true"},
                 "nbt":"{a:1}","components":{"damage":3},"predicates":{"custom_name":{},"damage":{}}},{}]"#,
            [
                vec![2, 1, 3],
                block("minecraft:stone"),
                block("minecraft:dirt"),
                vec![1, 2],
                string("age"),
                vec![0, 1],
                string("2"),
                vec![0],
                string("lit"),
                vec![1],
                string("true"),
                vec![1, 10, 3, 0, 1, b'a', 0, 0, 0, 1, 0, 1, component("damage"), 3, 2],
                vec![0, component("custom_name"), 10, 0, 1, predicate("damage"), 10, 0],
                vec![0; 5],
            ]
            .concat(),
        ),
        ("jukebox_playable", r#""cat""#, vec![2]),
        ("sulfur_cube_content", r#"{"id":"arrow","count":2}"#, arrow(2)),
        ("tropical_fish/pattern", r#""stripey""#, vec![0x81, 2]),
        ("tropical_fish/base_color", r#""orange""#, vec![1]),
        ("tropical_fish/pattern_color", r#""gray""#, vec![7]),
        (
            "sign_text_front",
            r#"{"messages":["a","b","c",""],"color":"red","has_glowing_text":true}"#,
            [text("a"), text("b"), text("c"), text(""), vec![0, 14, 1]].concat(),
        ),
        (
            "sign_text_back",
            r#"{"messages":["a","","",""],"filtered_messages":["","","",""]}"#,
            [text("a"), text("").repeat(3), vec![1], text("").repeat(4), vec![15, 0]].concat(),
        ),
        ("writable_book_content", r#"{"pages":["P"]}"#, [vec![1], string("P"), vec![0]].concat()),
        ("waxed", "{}", vec![]),
    ];
    for indexed in [false, true] {
        let names = Names::of(&world.data, &rec, indexed);
        for (name, value, bytes) in &cases {
            for key in [(*name).to_owned(), format!("minecraft:{name}")] {
                let components = Nbt::Compound(vec![(key, nbt(value))]);
                let s = shown_stack("stone", 1, Some(&components), &names).expect("known item");
                assert_eq!(s.added.len(), 1, "{name} read");
                assert_eq!(&s.added[0].1[..], &bytes[..], "{name}: {value}");
                assert_eq!(decoded(&world, &s), Some(s), "{name}: {value}");
            }
        }
    }
}

/// An unreadable component leaves the others in place, in a text and in a saved stack: the game answers
/// `{id:"stick",components:{nope:1}}` with an error and the stack without it. Enchantments that are not
/// known leave the others, here none. Bytes of the saved file mean nothing in a text.
#[test]
fn an_unreadable_component_is_left_out_of_a_shown_stack() {
    let world = TooltipWorld::new();
    let rec = received(&world);
    let names = Names::of(&world.data, &rec, true);
    let components =
        nbt(r#"{"enchantments":{"mod:unknown":1},"mod:component":{},"damage":3,"!minecraft:tool":{},"!mod:other":{}}"#);
    let s = shown_stack("minecraft:diamond_pickaxe", 2, Some(&components), &names).expect("known item");
    assert_eq!((s.count, s.added.len(), s.removed.len()), (2, 2, 1));
    assert_eq!((&s.added[0].1[..], &s.added[1].1[..]), (&[3][..], &[0][..]));
    let saved = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:diamond_pickaxe".into())),
        ("count".into(), Nbt::Int(2)),
        ("components".into(), components),
    ]);
    assert_eq!(stack_from_nbt(&saved, &names), Some(s));
    let raw = Nbt::Compound(vec![(format!("{SAVED_AS_NETWORK}minecraft:damage"), Nbt::ByteArray(vec![0xff; 3]))]);
    assert_eq!(shown_stack("stone", 1, Some(&raw), &names).map(|s| s.added.len()), Some(0));
    assert_eq!(shown_stack("mod:gem", 1, None, &names), None);
    assert_eq!(shown_stack("stone", 0, None, &names), None);
}

/// Bundles in one another beyond the limit: left out, without following them down.
#[test]
fn nested_stacks_are_bounded() {
    let world = TooltipWorld::new();
    let rec = received(&world);
    let names = Names::of(&world.data, &rec, true);
    let bundles = |depth: u32| {
        let mut v = nbt(r#"{"id":"arrow"}"#);
        for _ in 0..depth {
            let held = Nbt::Compound(vec![("bundle_contents".into(), Nbt::List(vec![v]))]);
            v = Nbt::Compound(vec![("id".into(), Nbt::String("bundle".into())), ("components".into(), held)]);
        }
        v.get("components").cloned()
    };
    let deep = shown_stack("bundle", 1, bundles(8).as_ref(), &names).expect("known item");
    assert_eq!(decoded(&world, &deep), Some(deep));
    shown_stack("bundle", 1, bundles(300).as_ref(), &names).expect("known item");
}

/// Tooltip of an item of the chat: enchantments, durability and description, as in an inventory.
#[test]
fn an_item_of_the_chat_has_its_whole_tooltip() {
    let world = TooltipWorld::new();
    let rec = received(&world);
    let names = Names::of(&world.data, &rec, true);
    let components = nbt(
        r#"{"minecraft:enchantments":{"minecraft:sharpness":5},"minecraft:lore":["Forged"],"minecraft:damage":10}"#,
    );
    let s = shown_stack("minecraft:diamond_sword", 1, Some(&components), &names).expect("known item");
    let lines: Vec<String> =
        crate::screens::tooltip_lines(&s, &world.items(), &world.enchantments, &world.english, true)
            .iter()
            .map(|l| l.iter().map(|c| c.c).collect())
            .collect();
    for want in ["Diamond Sword", "Sharpness V", "Forged", "Durability: 1551 / 1561"] {
        assert!(lines.iter().any(|l| l == want), "{want:?} missing from {lines:?}");
    }
}

/// Lines of the components that only the maps and the servers give: what an adventure item may break
/// and be placed on (every predicate, those with a state too), the song, the sulfur cube, the fish and
/// the sign; before, the tooltip of a text left them all out.
#[test]
fn the_lines_of_every_component_are_in_the_tooltip_of_a_text() {
    let world = TooltipWorld::new();
    let rec = received(&world);
    let names = Names::of(&world.data, &rec, true);
    let lines = |components: &str| -> Vec<String> {
        let s = shown_stack("minecraft:stick", 1, Some(&nbt(components)), &names).expect("known item");
        crate::screens::tooltip_lines(&s, &world.items(), &world.enchantments, &world.english, false)
            .iter()
            .map(|l| l.iter().map(|c| c.c).collect())
            .collect()
    };
    let shown = lines(
        r#"{"can_break":[{"blocks":"stone","state":{"lit":"true"},"nbt":"{a:1}"},{"blocks":["dirt","stone"]}]}"#,
    );
    let at = shown.iter().position(|l| l == "item.canBreak").expect("header");
    assert_eq!(&shown[at + 1..], ["block.minecraft.stone", "block.minecraft.dirt"]);
    for (components, want) in [
        (r#"{"can_place_on":{"state":{"lit":"true"}}}"#, "item.canUse.unknown"),
        (r#"{"sulfur_cube_content":{"id":"stone"}}"#, "entity.minecraft.sulfur_cube.content"),
        (
            r#"{"tropical_fish/pattern":"stripey","tropical_fish/base_color":"orange","tropical_fish/pattern_color":"gray"}"#,
            "entity.minecraft.tropical_fish.predefined.0",
        ),
        (r#"{"sign_text_front":{"messages":["Hello","","",""]}}"#, "  Hello"),
    ] {
        let shown = lines(components);
        assert!(shown.iter().any(|l| l == want), "{want:?} missing from {shown:?}");
    }
}
