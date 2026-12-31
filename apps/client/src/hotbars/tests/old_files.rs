//! `hotbar.nbt` files of 26.3, the official game's and ours, read then saved by this version. The numbers
//! are those of the registries of 26.3, written by hand.

use super::*;

fn c(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.to_owned())
}

fn saved(id: &str, count: i32, components: Vec<(&str, Nbt)>) -> Nbt {
    c(vec![("id", text(id)), ("count", Nbt::Int(count)), ("components", c(components))])
}

/// The received registries of a 26.4.1 server, a song of which came after 26.3.
fn world() -> Option<TabRowsWorld> {
    let mut world = TabRowsWorld::new()?;
    for (registry, names) in [
        ("minecraft:trim_material", &["minecraft:amethyst", "minecraft:copper"][..]),
        ("minecraft:trim_pattern", &["minecraft:bolt", "minecraft:coast"]),
        ("minecraft:jukebox_song", &["minecraft:far", "minecraft:flurry", "minecraft:mall"]),
        ("minecraft:cat_variant", &["minecraft:all_black", "minecraft:black"]),
    ] {
        let entries: Vec<(String, Option<Nbt>)> = names.iter().map(|n| ((*n).to_owned(), None)).collect();
        world.received.registry(registry, &entries);
    }
    Some(world)
}

/// A file of `version` whose first row starts with `stacks`, the second holding a stone.
fn file_of(folder: &str, version: i32, stacks: &[Nbt]) -> (Hotbars, PathBuf, Vec<u8>) {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("{folder}-{}", std::process::id())));
    std::fs::create_dir_all(&dir).expect("folder");
    let row = |stacks: &[Nbt]| {
        let mut row = stacks.to_vec();
        row.resize(9, Nbt::Compound(Vec::new()));
        Nbt::List(row)
    };
    let stone = c(vec![("id", text("minecraft:stone")), ("count", Nbt::Int(1))]);
    let root = c(vec![("DataVersion", Nbt::Int(version)), ("0", row(stacks)), ("1", row(&[stone]))]);
    let mut bytes = Vec::new();
    rc_proto::nbt::write_named(&mut bytes, "", &root);
    let file = dir.join("hotbar.nbt");
    std::fs::write(&file, &bytes).expect("hotbar.nbt written");
    (Hotbars::at(file.clone()), file, bytes)
}

fn read(file: &std::path::Path) -> Nbt {
    let bytes = std::fs::read(file).expect("hotbar.nbt");
    rc_proto::nbt::read_named(&mut Reader::new(&bytes)).expect("NBT").expect("root").1
}

/// Component `name` of the stack `v`.
fn component<'a>(v: &'a Nbt, name: &str) -> Option<&'a Nbt> {
    v.get("components")?.get(&format!("minecraft:{name}"))
}

fn slot(v: &Nbt, i: usize) -> &Nbt {
    let Some(Nbt::List(slots)) = component(v, "container") else { panic!("{v:?}") };
    slots[i].get("item").expect("item")
}

/// The official game's file: what 26.3 wrote without its sound because it was the usual one makes that
/// sound, in a held stack too. The file is written by a save only, all its rows converted then.
#[test]
fn the_official_file_of_26_3_is_converted() {
    let Some(world) = world() else { return };
    let eaten = || ("minecraft:consumable", c(vec![("consume_seconds", Nbt::Float(0.5))]));
    let held = c(vec![("slot", Nbt::Int(4)), ("item", saved("minecraft:diamond", 2, vec![eaten()]))]);
    let (mut hotbars, file, bytes) = file_of("rc-hotbar-official-26-3", 5023, &[
        saved("minecraft:diamond_sword", 1, vec![
            ("minecraft:enchantments", c(vec![("minecraft:sharpness", Nbt::Int(5))])),
            ("minecraft:equippable", c(vec![("slot", text("head"))])),
        ]),
        saved("minecraft:shulker_box", 1, vec![("minecraft:container", Nbt::List(vec![held]))]),
    ]);
    let names = Names::of(&world.data, &world.received, true);
    let row = hotbars.row(0, &names);
    let sword = stack_to_nbt(row[0].as_ref(), &names);
    assert_eq!(sword.get("id"), Some(&text("minecraft:diamond_sword")));
    assert_eq!(component(&sword, "enchantments").and_then(|e| e.get("minecraft:sharpness")), Some(&Nbt::Int(5)));
    let worn = component(&sword, "equippable").expect("equippable");
    assert_eq!(worn.get("equip_sound"), Some(&text("minecraft:item.armor.equip_generic")));
    assert_eq!(worn.get("shearing_sound"), Some(&text("minecraft:item.shears.snip")));
    let full = stack_to_nbt(row[1].as_ref(), &names);
    let sound = |v: &Nbt| component(slot(v, 0), "consumable").and_then(|e| e.get("sound")).cloned();
    assert_eq!(sound(&full), Some(text("minecraft:entity.generic.eat")));
    assert_eq!(std::fs::read(&file).expect("file"), bytes, "read, not written");

    hotbars.save(3, &world.row(), &names).expect("saved");
    let root = read(&file);
    assert_eq!(root.get("DataVersion"), Some(&Nbt::Int(5141)));
    let Some(Nbt::List(first)) = root.get("0") else { panic!("first row") };
    assert_eq!(sound(&first[1]), Some(text("minecraft:entity.generic.eat")), "a row that was not saved again");
    assert_eq!(Hotbars::at(file).row(0, &names), row);
}

/// Our file of 26.3: its network bytes are read with the numbers and the forms of 26.3, never as other
/// items. What numbers a sound goes, alone.
#[test]
fn our_file_of_26_3_keeps_its_items() {
    let Some(world) = world() else { return };
    let raw = |name: &str, bytes: &[u8]| (format!("rustcraft:network/minecraft:{name}"), Nbt::ByteArray(bytes.to_vec()));
    let stack = |id: &str, components: Vec<(String, Nbt)>| {
        c(vec![("id", text(id)), ("count", Nbt::Int(1)), ("components", Nbt::Compound(components))])
    };
    let half_a_second = [0x3F, 0, 0, 0];
    #[rustfmt::skip]
    let held: Vec<u8> = [
        // Three slots: 64 diamonds (1012), nothing, a sword (1050) with four components.
        &[3, 1, 0xF4, 0x07, 64, 0, 0, 0, 1, 0x9A, 0x08, 1, 4, 0][..],
        // Damage 7, sharpness 5.
        &[3, 7, 13, 1, 0, 5],
        // Tooltip without its damage, whose lines had no split of their own.
        &[18, 0, 1, 3],
        // Eaten in half a second, with the sound 702.
        &[24], &half_a_second, &[1, 0xBF, 0x05, 1, 0],
    ].concat();
    // Eaten with a sound of its own, `a:b`; worn on the chest with it, and sheared with `a:c`.
    let eaten = [&half_a_second[..], &[1, 0, 3, b'a', b':', b'b', 0, 1, 0]].concat();
    let worn = [3, 0, 3, b'a', b':', b'b', 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 3, b'a', b':', b'c', 0];
    let stacks = [
        stack("minecraft:shulker_box", vec![raw("container", &held)]),
        stack("minecraft:diamond_sword", vec![
            ("minecraft:damage".to_owned(), Nbt::Int(12)),
            raw("consumable", &[&half_a_second[..], &[1, 0xBF, 0x05, 1, 0]].concat()),
            raw("trim", &[2, 1]),
            raw("jukebox_playable", &[2]),
            raw("cat/variant", &[1]),
        ]),
        stack("minecraft:apple", vec![raw("consumable", &eaten), raw("equippable", &worn)]),
        // One predicate: polished tuff (1078).
        stack("minecraft:stick", vec![raw("can_break", &[1, 1, 2, 0xB6, 0x08, 0, 0, 0, 0])]),
    ];
    for indexed in [false, true] {
        let names = Names::of(&world.data, &world.received, indexed);
        let (mut hotbars, file, bytes) = file_of("rc-hotbar-ours-26-3", 5023, &stacks);
        let row = hotbars.row(0, &names).map(|s| stack_to_nbt(s.as_ref(), &names));
        let diamonds = slot(&row[0], 0);
        assert_eq!((diamonds.get("id"), diamonds.get("count")), (Some(&text("minecraft:diamond")), Some(&Nbt::Int(64))));
        let sword = slot(&row[0], 1);
        assert_eq!(sword.get("id"), Some(&text("minecraft:diamond_sword")));
        assert_eq!(component(sword, "damage"), Some(&Nbt::Int(7)));
        assert_eq!(component(sword, "enchantments"), Some(&c(vec![("minecraft:sharpness", Nbt::Int(5))])));
        assert_eq!(
            component(sword, "tooltip_display"),
            Some(&c(vec![("hidden_components", Nbt::List(vec![text("minecraft:damage")]))]))
        );
        assert_eq!(component(sword, "consumable"), None, "a sound that has no name any more");

        assert_eq!(component(&row[1], "damage"), Some(&Nbt::Int(12)));
        assert_eq!(component(&row[1], "consumable"), None);
        let trim = c(vec![("material", text("minecraft:copper")), ("pattern", text("minecraft:bolt"))]);
        assert_eq!(component(&row[1], "trim"), Some(&trim));
        assert_eq!(component(&row[1], "jukebox_playable"), Some(&text("minecraft:mall")));
        assert_eq!(component(&row[1], "cat/variant"), Some(&text("minecraft:black")));

        let own = |name: &str| Some(c(vec![("sound_id", text(name))]));
        let sound = |of: &str, key: &str| component(&row[2], of).and_then(|e| e.get(key)).cloned();
        assert_eq!(sound("consumable", "sound"), own("a:b"));
        assert_eq!(sound("equippable", "equip_sound"), own("a:b"));
        assert_eq!(sound("equippable", "shearing_sound"), own("a:c"));
        assert_eq!(component(&row[3], "can_break").and_then(|b| b.get("blocks")), Some(&text("minecraft:polished_tuff")));

        assert_eq!(std::fs::read(&file).expect("file"), bytes, "read, not written");
        hotbars.save(1, &world.row(), &names).expect("saved");
        let after = std::fs::read(&file).expect("file");
        assert!(!after.windows(17).any(|w| w == b"rustcraft:network"), "network bytes left in the file");
        let again = Hotbars::at(file).row(0, &names).map(|s| stack_to_nbt(s.as_ref(), &names));
        assert_eq!(again, row);
    }
}

/// Network bytes in a file of another version have numbers nobody knows: left out, the item stays.
#[test]
fn network_bytes_of_another_version_are_left_out() {
    let Some(world) = world() else { return };
    let names = Names::of(&world.data, &world.received, true);
    for version in [4903, 5141, 6000] {
        let raw = ("rustcraft:network/minecraft:container", Nbt::ByteArray(vec![1, 1, 0xF4, 0x07, 64, 0, 0]));
        let stack = saved("minecraft:shulker_box", 2, vec![raw, ("minecraft:damage", Nbt::Int(1))]);
        let (mut hotbars, ..) = file_of("rc-hotbar-other-version", version, &[stack]);
        let read = hotbars.row(0, &names)[0].clone().expect("the item stays");
        let id = |name| crate::stack::component_type_id(&world.data, name).expect("component");
        assert_eq!((read.item, read.count), (world.item("minecraft:shulker_box"), 2), "version {version}");
        assert_eq!(read.added, [(id("minecraft:damage"), vec![1].into_boxed_slice())], "version {version}");
    }
}

/// A file the rows do not hold in full is kept beside the one a save writes, never over an earlier one.
#[test]
fn a_file_that_is_not_read_in_full_is_kept() {
    let Some(world) = world() else { return };
    let names = Names::of(&world.data, &world.received, true);
    let raw = ("rustcraft:network/minecraft:container", Nbt::ByteArray(vec![1, 1, 0xF4, 0x07, 64, 0, 0]));
    let (_, file, left_out) =
        file_of("rc-hotbar-unconverted", 5141, &[saved("minecraft:shulker_box", 1, vec![raw])]);
    let kept = |suffix| std::fs::read(next_to(&file, suffix)).ok();
    for (bytes, suffix) in [(left_out, ".unconverted"), (b"damaged".to_vec(), ".unconverted2")] {
        std::fs::write(&file, &bytes).expect("hotbar.nbt written");
        let mut hotbars = Hotbars::at(file.clone());
        hotbars.save(0, &world.row(), &names).expect("saved");
        assert_eq!(kept(suffix), Some(bytes));
        hotbars.save(1, &world.row(), &names).expect("saved again");
        assert_eq!(Hotbars::at(file.clone()).row(1, &names).to_vec(), world.row());
    }
    assert_eq!(kept(".unconverted3"), None, "kept once");

    let mut hotbars = Hotbars::at(file.clone());
    hotbars.save(2, &world.row(), &names).expect("saved");
    assert_eq!(kept(".unconverted3"), None, "a file read in full is not kept");
}

/// The table of the entries that came after 26.3 leaves the sizes its registries had: it is to be completed
/// with each version of the game.
#[test]
fn the_registries_of_26_3_keep_their_sizes() {
    let Some(world) = world() else { return };
    let names = Names::of(&world.data, &world.received, true);
    for (registry, size) in [
        ("minecraft:item", 1658),
        ("minecraft:block", 1286),
        ("minecraft:data_component_type", 122),
        ("minecraft:entity_type", 161),
        ("minecraft:mob_effect", 40),
        ("minecraft:potion", 46),
    ] {
        let (_, since) = numbers_26_3::SINCE.iter().find(|(r, _)| *r == registry).expect("registry");
        let then = names.entries(registry).iter().filter(|n| !since.contains(&n.as_str())).count();
        assert_eq!((then, names.entries(registry).len()), (size, size + since.len()), "{registry}");
    }
}
