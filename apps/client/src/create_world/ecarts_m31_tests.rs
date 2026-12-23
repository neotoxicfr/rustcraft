//! World creation: data packs chosen like in the game (order, features, warnings, loading before they
//! are kept), questions and notifications, flat presets and single biome lists, blanks of the name.

use super::*;

fn root(name: &str) -> PathBuf {
    rc_testdata::scratch(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(name))
}

/// Pack `name` of `dir`: `more` follows the `pack` section of its `pack.mcmeta`.
fn pack(dir: &Path, name: &str, more: &str) {
    std::fs::create_dir_all(dir.join(name)).unwrap();
    let meta = format!(r#"{{"pack":{{"description":"Mine","min_format":121,"max_format":121}}{more}}}"#);
    std::fs::write(dir.join(name).join("pack.mcmeta"), meta).unwrap();
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

fn creation(folder: &Path) -> CreateWorld {
    let mut c = CreateWorld::base(Arc::new(VersionData::default()));
    c.pack_folder = PackFolder(Some(folder.to_owned()));
    c
}

fn open(c: &mut CreateWorld, chooser: Chooser) -> &mut Sub {
    let enabled = c.packs.enabled.clone();
    assert!(c.open_chooser(chooser, &enabled).is_empty());
    c.sub.last_mut().unwrap()
}

fn pack_screen(c: &mut CreateWorld) -> &mut PackScreen {
    match c.sub.last_mut() {
        Some(Sub::Packs(s)) => s,
        _ => panic!("data pack screen expected"),
    }
}

/// "Done" on the data pack screen.
fn done(c: &mut CreateWorld) {
    let chosen = pack_screen(c).chosen();
    c.sub.pop();
    c.choose_packs(&rc_text::Lang::default(), &chosen, Chooser::Packs);
}

/// The packs being loaded, once their loading has ended with `loaded`.
fn loaded(c: &mut CreateWorld, loaded: Result<(), String>) {
    let Some(Sub::Validating(v)) = c.sub.pop() else { panic!("loading expected") };
    c.validated(&rc_text::Lang::default(), loaded.map(|()| Loaded::default()), v.packs, v.from);
}

fn toast_of(m: &Msg) -> Option<(String, String)> {
    let Msg::Out(Out::Toast(b)) = m else { return None };
    let text = |c: &Component| rc_text::plain_string(c, &rc_text::Lang::default());
    Some((text(&b.0), b.1.as_ref().map(text).unwrap_or_default()))
}

/// The data pack screen is the one of the resource packs: the last pack chosen goes on top and wins, so
/// it comes last in the world, `vanilla` staying the lowest (the old screen wrote the pack first,
/// under `vanilla`, whose files then hid its own). `vanilla` can be removed, and comes back at the
/// end of the list.
#[test]
fn chosen_data_packs_win_over_vanilla() {
    let folder = root("test-m31-order");
    pack(&folder, "alpha", "");
    pack(&folder, "beta", "");
    let mut c = creation(&folder);
    open(&mut c, Chooser::Packs);
    let s = pack_screen(&mut c);
    s.toggle("file/alpha");
    s.toggle("file/beta");
    assert_eq!(s.lists()[1], ["file/beta", "file/alpha", "vanilla"]);
    s.toggle("vanilla");
    assert_eq!(s.lists()[0].last().map(String::as_str), Some("vanilla"));
    s.toggle("vanilla");
    assert_eq!(s.lists()[1], ["file/beta", "file/alpha", "vanilla"]);
    done(&mut c);
    loaded(&mut c, Ok(()));
    let packs = c.packs_to_write();
    assert_eq!(packs.enabled, ["vanilla", "file/alpha", "file/beta"]);
    assert_eq!(packs.disabled, ["minecart_improvements", "redstone_experiments", "trade_rebalance"]);
}

/// Texts of the data packs, sources included: the game's own are named by their id, except `vanilla`.
#[test]
fn data_packs_show_their_source() {
    let folder = root("test-m31-cards");
    pack(&folder, "alpha", "");
    let mut c = creation(&folder);
    open(&mut c, Chooser::Packs);
    let mut lang = rc_text::Lang::default();
    lang.map.insert("pack.nameAndSource".into(), "%s (%s)".into());
    let mut card = |id: &str| pack_screen(&mut c).card(id, &lang).expect("pack listed");
    let text = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(card("vanilla"), text("dataPack.vanilla.name", "dataPack.vanilla.description (pack.source.builtin)"));
    assert_eq!(
        card("trade_rebalance"),
        text("trade_rebalance", "dataPack.trade_rebalance.description (pack.source.feature)")
    );
    assert_eq!(card("file/alpha"), text("alpha", "Mine (pack.source.world)"));
}

/// Description of an experiment too long for its two lines: "..." ends the second one, which was cut
/// without a sign.
#[test]
fn long_experiment_description_ends_with_dots() {
    struct Fixed;
    impl rc_text::Metrics for Fixed {
        fn advance(&self, _: &str, _: char) -> (f32, f32) {
            (6.0, 0.0)
        }
    }
    let mut lang = rc_text::Lang::default();
    let line = |m: &[StyledChar]| m.iter().map(|c| c.c).collect::<String>();
    lang.map.insert("dataPack.x.description".into(), "word ".repeat(40).trim().to_owned());
    let lines = experiment_info(&Fixed, &lang, "x");
    assert_eq!(lines.len(), 2);
    assert!(!line(&lines[0]).ends_with("..."));
    assert!(line(&lines[1]).ends_with("..."), "{}", line(&lines[1]));
    lang.map.insert("dataPack.x.description".into(), "short".into());
    assert_eq!(experiment_info(&Fixed, &lang, "x").iter().map(|l| line(l)).collect::<Vec<_>>(), ["short"]);
}

/// A pack of the folder that asks for experimental features warns like the game's own feature packs,
/// lists them, and turns them on in the world. "Back" opens the data pack screen again on the packs
/// kept so far; the experiments screen never warns.
#[test]
fn features_of_the_folder_s_packs_count() {
    let folder = root("test-m31-features");
    pack(&folder, "alpha", r#","features":{"enabled":["minecraft:trade_rebalance"]}"#);
    let mut c = creation(&folder);
    open(&mut c, Chooser::Packs);
    pack_screen(&mut c).toggle("file/alpha");
    done(&mut c);
    let Some(Sub::ExpConfirm(e)) = c.sub.last() else { panic!("warning expected") };
    assert_eq!(e.rows, [(Component::text("alpha"), "minecraft:trade_rebalance".to_owned())]);
    assert!(c.close_sub().is_empty());
    assert_eq!(pack_screen(&mut c).lists()[1], ["vanilla"]);
    pack_screen(&mut c).toggle("file/alpha");
    done(&mut c);
    let Some(Sub::ExpConfirm(e)) = c.sub.pop() else { panic!("warning expected") };
    c.validate(&rc_text::Lang::default(), e.packs, Chooser::Packs);
    loaded(&mut c, Ok(()));
    assert_eq!(c.packs.features, ["minecraft:vanilla", "minecraft:trade_rebalance"]);
    // The same packs again: nothing to load, no second warning.
    open(&mut c, Chooser::Packs);
    done(&mut c);
    assert!(c.sub.is_empty());
    c.choose_packs(&rc_text::Lang::default(), &ids(&["vanilla", "redstone_experiments"]), Chooser::Experiments);
    assert!(matches!(c.sub.last(), Some(Sub::Validating(_))), "no warning from the experiments screen");
}

/// "Create" asks first when a chosen pack changes what the world generates, for a new world too; the
/// game's experimental features alone only count for a re-created one.
#[test]
fn experimental_settings_are_asked_about() {
    let folder = root("test-m31-question");
    pack(&folder, "biomes", "");
    let biome = folder.join("biomes").join("data").join("mine").join("worldgen").join("biome");
    std::fs::create_dir_all(&biome).unwrap();
    std::fs::write(biome.join("x.json"), b"{}").unwrap();
    pack(&folder, "recipes", "");
    let recipes = folder.join("recipes").join("data").join("mine").join("recipe");
    std::fs::create_dir_all(&recipes).unwrap();
    std::fs::write(recipes.join("x.json"), b"{}").unwrap();
    let mut c = creation(&folder);
    c.read = read_packs(Some(&folder));
    let mut asks = |chosen: &[&str], recreated: bool| {
        c.packs = Packs::of(&c.read, &ids(chosen));
        c.recreated = recreated;
        c.asks_before_creating()
    };
    assert!(asks(&["vanilla", "file/biomes"], false));
    assert!(!asks(&["vanilla", "file/recipes"], false));
    assert!(!asks(&["vanilla", "trade_rebalance"], false));
    assert!(asks(&["vanilla", "trade_rebalance"], true));
    assert!(!asks(&["vanilla"], true));
}

/// Packs that cannot be loaded are not kept: the question offers to choose again from the packs kept so
/// far, or (its second button and Escape) from `vanilla` alone.
#[test]
fn packs_that_cannot_load_are_chosen_again() {
    let folder = root("test-m31-refused");
    pack(&folder, "alpha", "");
    pack(&folder, "broken", "");
    let mut c = creation(&folder);
    c.read = read_packs(Some(&folder));
    c.packs = Packs::of(&c.read, &ids(&["vanilla", "file/alpha"]));
    for (reset, kept) in [(false, &["file/alpha", "vanilla"][..]), (true, &["vanilla"])] {
        open(&mut c, Chooser::Packs);
        pack_screen(&mut c).toggle("file/broken");
        done(&mut c);
        loaded(&mut c, Err("data/mine/recipe/x.json unreadable".into()));
        assert_eq!(c.packs.enabled, ["vanilla", "file/alpha"], "not kept");
        assert!(matches!(c.sub.last(), Some(Sub::Confirm(_, ConfirmKind::Invalid(Chooser::Packs)))));
        if reset {
            assert!(c.close_sub().is_empty());
        } else {
            c.sub.pop();
            open(&mut c, Chooser::Packs);
        }
        assert_eq!(pack_screen(&mut c).lists()[1], kept);
        c.sub.clear();
    }
}

/// The loading itself, in the background, on the game's files: an unreadable file of a chosen pack
/// refuses the whole choice.
#[test]
fn a_broken_pack_is_refused_by_the_loading() {
    let data = rc_testdata::version_data().expect("26.3 data cache missing");
    let folder = root("test-m31-broken");
    for (name, text) in [("fine", "{}"), ("broken", "{")] {
        pack(&folder, name, "");
        let tags = folder.join(name).join("data").join("mine").join("worldgen").join("biome");
        std::fs::create_dir_all(&tags).unwrap();
        std::fs::write(tags.join("x.json"), text).unwrap();
    }
    let mut c = creation(&folder);
    c.data = Arc::new(data);
    c.read = read_packs(Some(&folder));
    let lang = rc_text::Lang::default();
    for (id, kept) in [("file/broken", false), ("file/fine", true)] {
        c.choose_packs(&lang, &ids(&["vanilla", id]), Chooser::Packs);
        while matches!(c.sub.last(), Some(Sub::Validating(_))) {
            std::thread::yield_now();
            c.tick(&lang);
        }
        assert_eq!(c.packs.enabled.contains(&id.to_owned()), kept, "{id}");
        assert_eq!(c.sub.pop().is_none(), kept, "{id}");
    }
}

/// Every pack removed, `vanilla` included, then "Done": the load puts `vanilla` back and succeeds, so no
/// question comes and the world gets `vanilla`, the other packs being disabled (the choice was
/// refused). The same from the experiments screen once the only pack chosen has left the folder.
#[test]
fn no_pack_at_all_creates_with_vanilla() {
    let folder = root("test-m31-none");
    pack(&folder, "alpha", "");
    pack(&folder, "gone", "");
    let mut c = creation(&folder);
    c.data = Arc::new(rc_testdata::version_data().expect("26.3 data cache missing"));
    let lang = rc_text::Lang::default();
    let wait = |c: &mut CreateWorld| {
        assert!(matches!(c.sub.last(), Some(Sub::Validating(_))), "loading expected");
        while matches!(c.sub.last(), Some(Sub::Validating(_))) {
            std::thread::yield_now();
            c.tick(&lang);
        }
        assert!(c.sub.is_empty(), "no question");
    };
    open(&mut c, Chooser::Packs);
    pack_screen(&mut c).toggle("vanilla");
    assert!(pack_screen(&mut c).chosen().is_empty());
    done(&mut c);
    wait(&mut c);
    assert_eq!(c.packs.enabled, ["vanilla"]);
    let others = ["file/alpha", "file/gone", "minecart_improvements", "redstone_experiments", "trade_rebalance"];
    assert_eq!(c.packs.disabled, others);
    std::fs::remove_dir_all(folder.join("gone")).unwrap();
    c.choose_packs(&lang, &ids(&["file/gone"]), Chooser::Experiments);
    wait(&mut c);
    let packs = c.packs_to_write();
    assert_eq!(packs.enabled, ["vanilla"]);
    assert_eq!(packs.disabled, ["file/alpha", "minecart_improvements", "redstone_experiments", "trade_rebalance"]);
    assert_eq!(packs.features, ["minecraft:vanilla"]);
}

/// The folder of the packs cannot be made: the game's notification names the folder of the world to
/// come, and the creation is left.
#[test]
fn a_missing_pack_folder_leaves_the_creation() {
    let mut c = CreateWorld::base(Arc::new(VersionData::default()));
    c.target = "New World (1)".into();
    for chooser in [Chooser::Packs, Chooser::Experiments] {
        let out = c.open_chooser_on(None, chooser, &ids(&["vanilla"]));
        assert_eq!(toast_of(&out[0]), Some(("pack.copyFailure".into(), "New World (1)".into())));
        assert!(matches!(out[1..], [Msg::Pop]));
        assert!(c.sub.is_empty());
    }
}

/// World saved in `dir` with these generation settings besides the usual ones.
fn world(dir: &Path, more: &[(&str, Nbt)], data_packs: &[&str]) {
    let s = |v: &str| Nbt::String(v.into());
    let compound = |m: Vec<(&str, Nbt)>| Nbt::Compound(m.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
    let write = |path: &Path, v: &Nbt| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, rc_sim::nbtio::gzip(&rc_sim::nbtio::encode_root(v))).unwrap();
    };
    let list = |v: &[&str]| Nbt::List(v.iter().map(|x| s(x)).collect());
    let packs = compound(vec![("Enabled", list(data_packs)), ("Disabled", list(&[]))]);
    let version = Nbt::Int(rc_datafix::CURRENT_VERSION);
    let level = compound(vec![("DataVersion", version), ("LevelName", s("Old")), ("DataPacks", packs)]);
    write(&dir.join("level.dat"), &compound(vec![("Data", level)]));
    let source = compound(vec![("type", s("minecraft:multi_noise")), ("preset", s("minecraft:overworld"))]);
    let noise = s("minecraft:overworld");
    let generator = compound(vec![("type", s("minecraft:noise")), ("settings", noise), ("biome_source", source)]);
    let overworld = compound(vec![("type", s("minecraft:overworld")), ("generator", generator)]);
    let mut settings = vec![("seed", Nbt::Long(42)), ("dimensions", compound(vec![("minecraft:overworld", overworld)]))];
    settings.extend(more.iter().cloned());
    let file = dir.join("data").join("minecraft").join("world_gen_settings.dat");
    write(&file, &compound(vec![("data", compound(settings))]));
}

/// Re-creation of an old "customized" world: asked first, "Cancel" and Escape going back to the list as
/// it was; any other world shows the creation at once.
#[test]
fn an_old_customized_world_is_asked_about() {
    let root = root("test-m31-customized");
    let recreate = |dir: &Path| CreateWorld::recreate(&rc_text::Lang::default(), Arc::new(VersionData::default()), dir);
    world(&root.join("plain"), &[], &["vanilla"]);
    assert!(recreate(&root.join("plain")).unwrap().sub.is_empty());
    let held = rc_sim::lock::SessionLock::take(&root.join("plain")).unwrap();
    assert!(recreate(&root.join("plain")).is_err(), "open elsewhere");
    held.release();
    assert!(recreate(&root.join("plain")).is_ok());
    world(&root.join("old"), &[("legacy_custom_options", Nbt::String("{}".into()))], &["vanilla"]);
    let mut c = recreate(&root.join("old")).unwrap();
    assert!(matches!(c.sub.as_slice(), [Sub::Confirm(_, ConfirmKind::Customized)]));
    assert!(!c.gives_way(), "F3+F6 waits for the answer");
    assert!(recreate(&root.join("plain")).unwrap().gives_way());
    assert!(matches!(c.close_sub().as_slice(), [Msg::Close]));
}

/// Re-creation: packs of the world are chosen as its opening would, a new one of its folder included.
/// Their copy fails (a file already there): notification naming the world's own folder.
#[test]
fn recreation_takes_the_packs_the_opening_would() {
    let root = root("test-m31-recreate");
    let dir = root.join("world");
    world(&dir, &[], &["vanilla", "trade_rebalance"]);
    let mut c = CreateWorld::recreate(&rc_text::Lang::default(), Arc::new(VersionData::default()), &dir).unwrap();
    // Features not on in the world: its opening drops the pack.
    assert_eq!(c.packs.enabled, ["vanilla"]);
    assert!(c.notices.is_empty());
    let source = dir.join("datapacks");
    pack(&source, "gamma", "");
    std::fs::write(source.join("blocked.zip"), b"zip").unwrap();
    let folder = root.join("mcworld-test");
    std::fs::create_dir_all(folder.join("blocked.zip")).unwrap();
    c.pack_folder = PackFolder(Some(folder));
    c.copy_world_packs(&source);
    let place = source.display().to_string();
    assert_eq!(c.notices.iter().map(toast_of).collect::<Vec<_>>(), [Some(("pack.copyFailure".into(), place))]);
}

/// Links met by a copy: a folder reached by a link arrives empty, a file as its content, a link that
/// leads nowhere fails.
#[test]
fn copied_links_become_what_they_lead_to() {
    // Folder: a junction where Windows does not allow links, which counts as a link here.
    #[cfg(windows)]
    let link_dir = |to: &Path, at: &Path| {
        let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
        std::os::windows::fs::symlink_dir(to, at).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J", &native(at), &native(to)])
                .output()
                .is_ok_and(|o| o.status.success())
    };
    #[cfg(windows)]
    let link = |to: &Path, at: &Path| std::os::windows::fs::symlink_file(to, at);
    #[cfg(unix)]
    let link = |to: &Path, at: &Path| std::os::unix::fs::symlink(to, at);
    #[cfg(unix)]
    let link_dir = |to: &Path, at: &Path| link(to, at).is_ok();
    let root = root("test-m31-links");
    let (from, outside) = (root.join("from"), root.join("outside"));
    std::fs::create_dir_all(from.join("inner")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("note.txt"), b"note").unwrap();
    assert!(link_dir(&outside, &from.join("folder")), "link to a folder");
    let real = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink());
    let first = root.join("first");
    copy_folder(&from, &first).unwrap();
    let folder = first.join("folder");
    assert!(real(&folder) && std::fs::read_dir(&folder).unwrap().next().is_none(), "empty folder");
    if link(&outside.join("note.txt"), &from.join("inner/note.txt")).is_err() {
        eprintln!("symbolic links not allowed here: linked files not tested");
        return;
    }
    let to = root.join("to");
    copy_folder(&from, &to).unwrap();
    assert!(real(&to.join("inner/note.txt")));
    assert_eq!(std::fs::read(to.join("inner/note.txt")).unwrap(), b"note");
    link(&outside.join("gone.txt"), &from.join("broken.txt")).unwrap();
    assert!(copy_folder(&from, &root.join("again")).is_err());
}

/// Single biome: a search that hides the biome's row outlines none, even once the row is back, and the
/// biome stays the one "Done" gives (it was lost).
#[test]
fn searching_a_biome_keeps_the_chosen_one() {
    let shown = |v: &[&str]| v.iter().map(|id| ((*id).to_owned(), (*id).to_owned())).collect::<Vec<_>>();
    let mut b = Buffet::new("minecraft:plains".into());
    b.shown = shown(&["minecraft:desert", "minecraft:plains"]);
    b.panel = Panel::new(vec![Widget::button(B_DONE, 0, 0, 150, "Done")]);
    assert_eq!(b.highlighted_row(), Some(1));
    assert!(matches!(b.on_event(Event::Edit(B_SEARCH)), SubOut::None));
    b.shown = shown(&["minecraft:desert"]);
    assert_eq!(b.highlighted_row(), None);
    b.shown = shown(&["minecraft:desert", "minecraft:plains"]);
    assert_eq!(b.highlighted_row(), None, "until the player chooses a row");
    assert!(b.panel.get(B_DONE).unwrap().active);
    assert!(matches!(b.on_event(Event::Press(B_DONE)), SubOut::Biome(id) if id == "minecraft:plains"));
    b.on_event(Event::Select(0));
    assert_eq!(b.highlighted_row(), Some(0));
    assert!(matches!(b.on_event(Event::Press(B_DONE)), SubOut::Biome(id) if id == "minecraft:desert"));
}

/// Flat presets walked with the arrows: outlined only, the settings are taken by Enter, Space or a click.
#[test]
fn arrows_do_not_take_a_flat_preset() {
    use winit::keyboard::ModifiersState;
    let mut settings = default_flat();
    set_layers(&mut settings, &[("minecraft:stone".into(), 3)]);
    let presets = [rc_sim::storage::FlatPreset { id: "x".into(), display: "minecraft:stone".into(), settings }];
    let mut p = FlatPresets::new(&default_flat());
    let mut select = Widget::button(PR_SELECT, 0, 0, 150, "Use");
    select.active = false;
    p.panel = Panel::new(vec![select]);
    let mut list = List::new(0, 80, 400, 200, 220, 24);
    list.arrows_only_highlight = true;
    list.entries = vec![Entry { top: 0, h: 24, label: Vec::new() }];
    p.panel.list = Some(list);
    let before = p.text.clone();
    let key = |p: &mut FlatPresets, k: KeyCode| {
        let (events, _) = feed(&mut p.panel, &In::Key(k, ModifiersState::empty()));
        for e in events {
            assert!(matches!(p.on_event(e, &[], &presets), SubOut::None));
        }
    };
    key(&mut p, KeyCode::ArrowDown);
    assert_eq!(p.panel.list.as_ref().unwrap().selected, Some(0));
    assert_eq!(p.text, before);
    assert!(p.panel.get(PR_SELECT).unwrap().active);
    key(&mut p, KeyCode::Enter);
    assert!(p.text.starts_with("3*minecraft:stone"), "{}", p.text);
}

/// Name of the world: only the blanks the game cuts are cut, and a name left empty stays empty.
#[test]
fn world_name_is_cut_like_the_game() {
    let mut c = CreateWorld::base(Arc::new(VersionData::default()));
    c.target = "New World".into();
    let mut name = |s: &str| {
        c.name = s.into();
        c.new_world().name
    };
    assert_eq!(name(" \t A b \u{1} "), "A b");
    assert_eq!(name("\u{a0}A\u{3000}"), "\u{a0}A\u{3000}");
    assert_eq!(name("   "), "");
}

/// The default name fills the field of a new world only: a world saved without a name is re-created
/// without one, its folder alone takes the default name.
#[test]
fn a_world_without_a_name_is_recreated_without_one() {
    let dir = root("test-m31-no-name").join("world");
    world(&dir, &[], &["vanilla"]);
    let file = dir.join("level.dat");
    let mut level = rc_sim::nbtio::read_dat(&file).unwrap();
    let Nbt::Compound(m) = &mut level else { panic!("level.dat") };
    let Some((_, Nbt::Compound(data))) = m.iter_mut().find(|(k, _)| *k == "Data") else { panic!("Data") };
    data.iter_mut().find(|(k, _)| *k == "LevelName").unwrap().1 = Nbt::String("".into());
    std::fs::write(&file, rc_sim::nbtio::gzip(&rc_sim::nbtio::encode_root(&level))).unwrap();
    let mut c = CreateWorld::recreate(&rc_text::Lang::default(), Arc::new(VersionData::default()), &dir).unwrap();
    c.name_new_world("New World");
    assert_eq!((c.name.as_str(), c.new_world().name.as_str()), ("", ""));
    assert_eq!(c.folder_base("New World"), "New World");
    let mut c = CreateWorld::fresh(Arc::new(VersionData::default()));
    c.name_new_world("New World");
    assert_eq!((c.name.as_str(), c.new_world().name.as_str()), ("New World", "New World"));
}
