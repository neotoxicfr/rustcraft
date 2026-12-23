//! Data packs at the creation and at the opening of a world: linked packs, declared formats,
//! choices that cannot load, safe mode. The tests on a real world need the 26.3 data cache and the
//! client jar (absent: FAILURE).

use super::tests::{link_dir, pack};
use super::*;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_owned()).collect()
}

fn scratch(tag: &str) -> PathBuf {
    rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m31-{tag}-{}", std::process::id())))
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    std::fs::write(path, text).expect("file");
}

fn folder_pack(root: &Path, format: &str) {
    write(&root.join("pack.mcmeta"), &format!(r#"{{"pack":{{"description":"d"{format}}}}}"#));
}

/// Only the blanks the game removes leave the ends of a seed and of a renamed world, and a seed
/// written with the digits of any script is that number.
#[test]
fn seed_and_name_blanks_follow_the_game() {
    use crate::newworld::seed_from_text;
    assert_eq!(seed_from_text(" \t42\n"), 42);
    assert_eq!(seed_from_text("\u{a0}1"), 160 * 31 + 49);
    assert_eq!(seed_from_text("\u{ff11}\u{ff12}"), 12);
    assert_eq!(seed_from_text("-\u{661}\u{969}"), -13);
    assert_eq!(seed_from_text("\u{ff11}a"), 0xff11 * 31 + 97);
    let world = scratch("rename");
    std::fs::create_dir_all(&world).expect("folder");
    let root = Nbt::Compound(vec![("Data".into(), Nbt::Compound(Vec::new()))]);
    std::fs::write(world.join("level.dat"), crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).expect("level.dat");
    crate::storage::rename(&world, " \u{3000}Name\u{a0} ").expect("rename");
    let level = crate::storage::read_level(&world, false).expect("level.dat");
    assert_eq!(level.get("Data").and_then(|d| d.get("LevelName")), Some(&Nbt::String("\u{3000}Name\u{a0}".into())));
}

/// A pack linked into `datapacks` is taken under the name of the link when the allowed list
/// names its target, and only then; so is a pack that holds such a link.
#[test]
fn linked_packs_follow_the_allowed_list() {
    let root = scratch("links");
    let (outside, dir) = (root.join("outside"), root.join("datapacks"));
    folder_pack(&outside.join("mine"), "");
    folder_pack(&dir.join("holder"), "");
    write(&outside.join("extra/x.json"), "{}");
    if !link_dir(&outside.join("mine"), &dir.join("linked")) || !link_dir(&outside.join("extra"), &dir.join("holder/extra")) {
        eprintln!("links not allowed here: test skipped");
        return;
    }
    let ids = |rules: &SymlinkRules| {
        let mut ids: Vec<String> = folder_packs(&dir, rules).into_iter().map(|p| p.id).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&SymlinkRules::default()), s(&[]));
    // The target as the link holds it (a junction may write it with its own prefix).
    let target = std::fs::read_link(dir.join("linked")).expect("link").display().to_string();
    let allowed = target.strip_suffix("mine").expect("target").to_owned();
    let rules = SymlinkRules::parse(&format!("[prefix]{allowed}")).expect("rules");
    assert_eq!(ids(&rules), s(&["file/holder", "file/linked"]));
}

/// The formats a data pack declares, against the game's own.
#[test]
fn data_pack_formats_are_compared() {
    let root = scratch("formats");
    let cases = [
        ("current", r#","min_format":121,"max_format":121"#, Compat::Compatible),
        ("old", r#","pack_format":48"#, Compat::TooOld),
        ("new", r#","min_format":130,"max_format":130"#, Compat::TooNew),
        ("silent", "", Compat::Unknown),
    ];
    for (name, format, _) in &cases {
        folder_pack(&root.join(name), format);
    }
    let packs = folder_packs(&root, &SymlinkRules::default());
    for (name, _, compat) in cases {
        let found = packs.iter().find(|p| p.id == format!("file/{name}")).expect("pack listed whatever its format");
        assert_eq!(found.compat, compat, "{name}");
    }
}

#[test]
fn features_of_the_chosen_packs_are_in_registry_order() {
    let avail = [
        pack("vanilla", Source::BuiltIn, &["minecraft:vanilla"]),
        pack("file/late", Source::World, &["minecraft:minecart_improvements", "minecraft:trade_rebalance"]),
        pack("file/other", Source::World, &["minecraft:redstone_experiments"]),
    ];
    assert_eq!(
        chosen_features(&avail, &s(&["file/late", "vanilla"])),
        s(&["minecraft:vanilla", "minecraft:trade_rebalance", "minecraft:minecart_improvements"])
    );
    assert_eq!(chosen_features(&avail, &s(&["vanilla"])), s(&["minecraft:vanilla"]));
}

/// The first file that stops the load: only the folders the game reads, the registries only at
/// the opening, and only the files of a pack of the world.
#[test]
fn unreadable_files_stop_the_load() {
    let jar = |files: &[(&str, &str, bool)]| Jar {
        files: files.iter().map(|(k, v, _)| ((*k).to_owned(), Arc::from(v.as_bytes()))).collect(),
        origins: files.iter().filter(|f| f.2).map(|(k, ..)| ((*k).to_owned(), StackedFrom::WorldPack)).collect(),
        generation: Default::default(),
    };
    let fine = jar(&[
        ("data/x/recipe/a.json", "{}", true),
        ("data/x/worldgen/density_function/n.json", "0.5", true),
        ("data/x/notes/a.json", "not json", true),
        ("data/x/worldgen/notes/a.json", "not json", true),
        ("data/x/function/f.mcfunction", "say", true),
        ("data/x/recipe/base.json", "not json", false),
    ]);
    assert_eq!(unloadable_file(&fine, false), None);
    for (key, text, on_reload) in [
        ("data/x/recipe/a.json", "{", true),
        ("data/x/recipe/a.json", "[]", true),
        ("data/x/loot_table/deep/a.json", "", true),
        ("data/x/worldgen/biome/a.json", "1", false),
        ("data/x/worldgen/noise/a.json", "{", false),
        ("data/x/damage_type/a.json", "{", false),
        ("data/x/dimension/a.json", "{", false),
    ] {
        let jar = jar(&[(key, text, true)]);
        assert_eq!(unloadable_file(&jar, false), Some(key), "{key} {text}");
        assert_eq!(unloadable_file(&jar, true), on_reload.then_some(key), "{key} {text} on reload");
    }
}

/// Safe mode: the base pack, the feature packs the world's flags impose, nothing disabled.
#[test]
fn safe_mode_keeps_only_the_game_s_packs() {
    let world = scratch("safe");
    folder_pack(&world.join("datapacks/p"), "");
    let safe = OpenRules { safe_mode: true, ..OpenRules::default() };
    let list = |v: &[&str]| Nbt::List(v.iter().map(|x| Nbt::String((*x).into())).collect());
    let config = Nbt::Compound(vec![("Enabled".into(), list(&["vanilla", "file/p"])), ("Disabled".into(), list(&["trade_rebalance"]))]);
    let data = Nbt::Compound(vec![
        ("DataPacks".into(), config),
        ("enabled_features".into(), list(&["minecraft:vanilla", "minecraft:trade_rebalance"])),
    ]);
    let (avail, sel) = opening_choice(&builtin_cards(), &world, Some(&data), OpenRules::default());
    assert!(avail.iter().any(|p| p.id == "file/p") && sel.enabled.contains(&"file/p".to_owned()));
    let (avail, sel) = opening_choice(&builtin_cards(), &world, Some(&data), safe);
    assert!(!avail.iter().any(|p| p.id == "file/p"));
    assert_eq!(sel.enabled, s(&["vanilla", "trade_rebalance"]));
    assert_eq!(sel.disabled, s(&[]));
    assert_eq!(sel.features, s(&["minecraft:vanilla", "minecraft:trade_rebalance"]));
}

/// A pack that brings only the game's own dimensions, unchanged, leaves the settings stable.
#[test]
fn a_pack_dimension_of_another_shape_is_experimental() {
    let root = scratch("dims");
    folder_pack(&root.join("p"), "");
    let file = root.join("p/data/minecraft/dimension/the_nether.json");
    let nether = |settings: &str| {
        format!(
            r#"{{"type":"the_nether","generator":{{"type":"noise","settings":"{settings}","biome_source":{{"type":"multi_noise","preset":"nether"}}}}}}"#
        )
    };
    let unstable = |enabled: &[&str]| unstable_data(&folder_packs(&root, &SymlinkRules::default()), &s(enabled));
    write(&file, &nether("nether"));
    assert!(!unstable(&["vanilla", "file/p"]));
    write(&file, &nether("caves"));
    assert!(unstable(&["vanilla", "file/p"]));
    assert!(!unstable(&["vanilla"]), "pack not chosen");
}

/// On the game's real data: a choice loads or not, for a new world and for an existing one.
#[test]
fn choices_that_cannot_load_are_refused() {
    let data = rc_testdata::version_data().expect("26.3 data cache missing");
    let root = scratch("check");
    folder_pack(&root.join("p"), "");
    let recipe = root.join("p/data/x/recipe/a.json");
    write(&recipe, "{}");
    let avail = || {
        let mut v = builtin_cards();
        v.extend(folder_packs(&root, &SymlinkRules::default()));
        v
    };
    let verdict = |enabled: &[&str]| check(&data, &avail(), &s(enabled), true);
    assert_eq!(verdict(&["vanilla"]), Ok(()));
    assert_eq!(verdict(&["vanilla", "file/p", "trade_rebalance"]), Ok(()));
    assert!(verdict(&["file/p"]).is_err(), "nothing fills the registries");
    assert!(verdict(&["trade_rebalance"]).is_err(), "nothing fills the registries");
    write(&recipe, "{");
    assert_eq!(verdict(&["vanilla", "file/p"]), Err("data/x/recipe/a.json unreadable".into()));
    assert_eq!(verdict(&["vanilla"]), Ok(()), "pack not chosen");
    write(&recipe, "{}");
    // A filter of the pack that empties a registry.
    write(
        &root.join("p/pack.mcmeta"),
        r#"{"pack":{"description":"d"},"filter":{"block":[{"path":"painting_variant/.*"}]}}"#,
    );
    assert_eq!(verdict(&["vanilla", "file/p"]), Err("registry painting_variant empty".into()));
}

/// Lists of a creation as its load takes them: no pack left gives `vanilla`, another choice without
/// `vanilla` stays as it is; a pack gone since leaves, a new one of the folder joins, the game's
/// feature packs never do on their own.
#[test]
fn a_creation_without_a_pack_takes_vanilla() {
    let avail = [
        pack("file/a", Source::World, &[VANILLA_FLAG, "minecraft:trade_rebalance"]),
        pack("trade_rebalance", Source::Feature, &["minecraft:trade_rebalance"]),
        pack("vanilla", Source::BuiltIn, &[VANILLA_FLAG]),
    ];
    let all = s(&["file/a", "trade_rebalance", "vanilla"]);
    let choice = |enabled: &[&str], disabled: &[String]| new_world_choice(&avail, &s(enabled), disabled);
    assert_eq!(choice(&[], &all), ["vanilla"]);
    assert_eq!(choice(&["file/gone"], &all), ["vanilla"]);
    assert_eq!(choice(&["file/a"], &all[1..]), ["file/a"]);
    assert_eq!(choice(&["vanilla", "file/gone"], &all[..2]), ["vanilla"]);
    assert_eq!(choice(&["vanilla"], &[]), ["vanilla", "file/a"]);
}

/// A namespace linked into a pack brings its biomes like one written there: the world's settings are
/// experimental. What the pack does not read (a link below a listed folder) does not count.
#[test]
fn registry_data_is_seen_through_a_linked_namespace() {
    let root = scratch("linked-registries");
    write(&root.join("outside/worldgen/biome/b.json"), "{}");
    let made = |name: &str, link: &str| {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join(link).parent().expect("parent")).expect("folder");
        let target = if name == "read" { "outside" } else { "outside/worldgen/biome" };
        link_dir(&root.join(target), &dir.join(link)).then(|| Pack { loc: Loc::Dir(dir), ..pack("file/p", Source::World, &[]) })
    };
    let (Some(read), Some(ignored)) = (made("read", "data/x"), made("ignored", "data/x/worldgen/biome")) else {
        eprintln!("links not allowed here: test skipped");
        return;
    };
    assert!(unstable_data(&[read], &s(&["file/p"])));
    assert!(!unstable_data(&[ignored], &s(&["file/p"])));
}

/// `/reload` with a file that stops it: the data, the chosen packs and the recipes stay.
#[test]
fn a_reload_that_cannot_load_changes_nothing() {
    use crate::newworld::{NewWorld, Preset, create_world};
    let data = Arc::new(rc_testdata::version_data().expect("26.3 data cache missing"));
    let dir = scratch("reload");
    let mut w = NewWorld::new("reload");
    w.seed = 1;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    let file = |path: &str| dir.join("datapacks/p").join(path);
    folder_pack(&file(""), "");
    let recipe = |out: &str| {
        format!(r#"{{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:dirt"],"result":{{"id":"minecraft:{out}"}}}}"#)
    };
    write(&file("data/x/recipe/a.json"), &recipe("diamond"));
    let mut p = crate::blocks::probe::Probe::open(&dir, data);
    let names = |p: &crate::blocks::probe::Probe| -> Vec<String> {
        p.s.life.recipes.list.iter().filter(|r| r.id.starts_with("x:")).map(|r| r.id.clone()).collect()
    };
    let enabled = |p: &crate::blocks::probe::Probe| config_of(p.s.level.root.get("Data")).0;
    assert_eq!(names(&p), s(&["x:a"]));
    write(&file("data/x/recipe/b.json"), &recipe("emerald"));
    write(&file("data/x/advancement/c.json"), "{");
    folder_pack(&dir.join("datapacks/q"), "");
    assert!(!p.s.s9_reload(), "refused");
    assert_eq!(names(&p), s(&["x:a"]));
    assert_eq!(enabled(&p), s(&["vanilla", "file/p"]));
    std::fs::remove_file(file("data/x/advancement/c.json")).expect("removed");
    assert!(p.s.s9_reload());
    assert_eq!(names(&p), s(&["x:a", "x:b"]));
    assert_eq!(enabled(&p), s(&["vanilla", "file/p", "file/q"]));
}

/// Files the game reads although they are not plain UTF-8 JSON: a byte order mark at the start, bytes
/// of another encoding. The world opens with them, from a folder and from an archive, and their
/// content is there; a second mark or a broken file still stops the load.
#[test]
fn files_of_other_editors_are_read() {
    use crate::newworld::{NewWorld, Preset, create_world};
    let data = Arc::new(rc_testdata::version_data().expect("26.3 data cache missing"));
    let dir = scratch("encodings");
    let mut w = NewWorld::new("encodings");
    w.seed = 1;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    let recipe: &[u8] = br#"{"type":"minecraft:crafting_shapeless","group":"@","ingredients":["minecraft:dirt"],"result":{"id":"minecraft:diamond"}}"#;
    let latin: Vec<u8> = recipe.iter().map(|b| if *b == b'@' { 0xe9 } else { *b }).collect();
    let marked = |b: &[u8]| [b"\xef\xbb\xbf", b].concat();
    let files = [
        ("data/x/recipe/marked.json", marked(recipe)),
        ("data/x/recipe/latin.json", latin),
        ("data/x/tags/function/all.json", marked(br#"{"values":["x:hello"]}"#)),
        ("data/x/function/hello.mcfunction", b"say \xe9".to_vec()),
    ];
    let place = |file: &str, bytes: &[u8]| {
        let path = dir.join("datapacks/p").join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, bytes).expect("file");
    };
    folder_pack(&dir.join("datapacks/p"), "");
    let archive = std::fs::File::create(dir.join("datapacks/z.zip")).expect("archive");
    let mut z = zip::ZipWriter::new(archive);
    let mut add = |name: &str, bytes: &[u8]| {
        z.start_file(name, zip::write::SimpleFileOptions::default()).expect("entry");
        std::io::Write::write_all(&mut z, bytes).expect("entry");
    };
    add("pack.mcmeta", br#"{"pack":{"description":"d"}}"#);
    for (file, bytes) in &files {
        place(file, bytes);
        add(&file.replacen("data/x/", "data/z/", 1), bytes);
    }
    z.finish().expect("archive");
    assert_eq!(check_world(&data, &dir, OpenRules::default()).map(|_| ()), Ok(()));
    let p = crate::blocks::probe::Probe::open(&dir, data.clone());
    let mut recipes: Vec<&str> =
        p.s.life.recipes.list.iter().map(|r| r.id.as_str()).filter(|id| id.starts_with("x:") || id.starts_with("z:")).collect();
    recipes.sort_unstable();
    assert_eq!(recipes, ["x:latin", "x:marked", "z:latin", "z:marked"]);
    assert!(p.s.cmd.functions.contains_key("x:hello") && p.s.cmd.functions.contains_key("z:hello"));
    assert_eq!(p.s.cmd.function_tags.get("x:all").map(|t| t.to_vec()), Some(s(&["x:hello"])));
    drop(p);
    for broken in [marked(&marked(recipe)), marked(b"{")] {
        place("data/x/recipe/marked.json", &broken);
        assert_eq!(check_world(&data, &dir, OpenRules::default()), Err("data/x/recipe/marked.json unreadable".into()));
    }
}

/// Nesting, numbers and escapes that the game reads and our values refuse do not stop the load.
#[test]
fn what_only_our_reader_refuses_does_not_stop_the_load() {
    let deep = format!("{{\"a\":{}{}}}", "[".repeat(200), "]".repeat(200));
    for text in [deep.as_str(), r#"{"a":"\ud83d"}"#, r#"{"a":1e999}"#] {
        assert!(serde_json::from_str::<Value>(text).is_err(), "{text}");
        let key = "data/x/recipe/a.json".to_owned();
        let jar = Jar {
            files: [(key.clone(), Arc::from(text.as_bytes()))].into(),
            origins: [(key, StackedFrom::WorldPack)].into_iter().collect(),
            generation: Default::default(),
        };
        assert_eq!(unloadable_file(&jar, false), None, "{text}");
    }
}

/// One of the game's dimensions written with a byte order mark is judged on its content.
#[test]
fn a_marked_pack_dimension_is_judged_on_its_content() {
    let root = scratch("marked-dimension");
    folder_pack(&root.join("p"), "");
    let end = r#"{"type":"the_end","generator":{"type":"noise","settings":"end","biome_source":{"type":"the_end"}}}"#;
    write(&root.join("p/data/minecraft/dimension/the_end.json"), &format!("\u{feff}{end}"));
    assert!(!unstable_data(&folder_packs(&root, &SymlinkRules::default()), &s(&["vanilla", "file/p"])));
}
