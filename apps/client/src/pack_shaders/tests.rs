//! What a load of the resources does with the shaders of the packs: small packs of our own under a made-up judge, then
//! the shaders of the installed game judged by its own compiler.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use rc_assets::source::Source;
use rc_data::Install;
use rc_testdata::{VERSION, need};

use super::*;
use crate::resources::{Dropped, recover};

const TEXT: &str = "assets/minecraft/shaders/core/text.fsh";
const FOG: &str = "assets/minecraft/shaders/include/fog.glsl";
/// A game of two shaders.
const GAME: &[(&str, &str)] =
    &[(TEXT, "#include <fog.glsl>\nvoid main() {}\n"), (FOG, "float fog() { return 1.0; }\n")];

pub(crate) fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, text).expect("write");
    }
}

/// The small game, and packs beside it in folders named after them.
pub(crate) struct SmallGame(PathBuf);

impl SmallGame {
    pub(crate) fn new(test: &str) -> SmallGame {
        let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-app-{test}")));
        write(&root.join("game"), GAME);
        SmallGame(root)
    }

    pub(crate) fn pack(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = self.0.join(name);
        std::fs::create_dir_all(&root).expect("pack");
        write(&root, files);
        root
    }

    pub(crate) fn assets(&self, packs: &[PathBuf]) -> Assets {
        let packs = packs.iter().map(|p| Source::dir(p).as_pack());
        Assets::new(packs.chain([Source::dir(&self.0.join("game"))]).collect())
    }

    /// A load of `packs` (top first) whose judge refuses a text with the word `mistake`. Gives the number of packs.
    pub(crate) fn load(&self, packs: &[PathBuf]) -> Option<(Option<Arc<PackShaderSources>>, usize)> {
        judged_beside(&self.assets(packs), |replaced| Ok(refuse_mistakes(replaced)), || Some(packs.len()))
    }
}

/// Files of a pack whose shader the made-up judge accepts, or refuses.
pub(crate) const GOOD_SHADER: &[(&str, &str)] = &[(TEXT, "void main() { /* mine */ }\n")];
pub(crate) const REFUSED_SHADER: &[(&str, &str)] = &[(TEXT, "mistake\n")];

fn refuse_mistakes(replaced: &Replaced) -> Verdict {
    let texts = replaced.programs.iter().map(|p| (&p.id, &replaced.sources.programs[p]));
    let refused = texts.filter(|(_, text)| text.contains("mistake")).map(|(id, _)| (id.clone(), "mistake".into()));
    Verdict { refused: refused.collect(), ..Default::default() }
}

fn never(_: &Replaced) -> Result<Verdict, Unjudged> {
    panic!("nothing to judge")
}

/// A refused shader is a failed load, like an unreadable default font: whichever pack it comes from, the player's
/// packs and those of the server being loaded go, those in use stay. The shaders of packs were not looked at before:
/// everything was loaded.
#[test]
fn a_refused_shader_takes_the_packs_away() {
    let g = SmallGame::new("recover");
    let (good, bad, used) =
        (g.pack("good", GOOD_SHADER), g.pack("bad", REFUSED_SHADER), g.pack("used", &[("pack.png", "")]));
    let run = |server: &[&PathBuf], player: &PathBuf| {
        let server: Vec<PathBuf> = server.iter().map(|p| (*p).clone()).collect();
        let tried = RefCell::new(Vec::new());
        let ((shaders, packs), dropped) =
            recover(&server, std::slice::from_ref(player), std::slice::from_ref(&used), |packs| {
                tried.borrow_mut().push(packs.len());
                g.load(packs)
            });
        (dropped, packs, shaders.is_some(), tried.into_inner())
    };
    assert_eq!(run(&[&good, &used], &good), (Dropped::Nothing, 3, true, vec![3]));
    assert_eq!(run(&[&used], &bad), (Dropped::ToInUse, 1, false, vec![2, 1]), "pack of the player");
    assert_eq!(run(&[&bad, &used], &good), (Dropped::ToInUse, 1, false, vec![3, 1]), "pack of the server");
    assert_eq!(run(&[&bad, &used], &bad), (Dropped::ToInUse, 1, false, vec![3, 1]), "both");
    // The pack on top wins file by file: the faulty text below it is not part of the stack.
    assert_eq!(run(&[&good, &used], &bad), (Dropped::Nothing, 3, true, vec![3]), "hidden fault");
}

/// Two files the game gives the same name fail the load before anything is compiled, with or without a compiler.
#[test]
fn two_includes_of_the_same_name_fail_without_a_judge() {
    let g = SmallGame::new("names");
    let twice = g.pack("twice", &[("assets/minecraft/shaders/include-fog.glsl", "float fog() { return 1.0; }\n")]);
    let loaded = judged_beside(&g.assets(&[twice]), never, || Some(()));
    assert!(loaded.is_none());
}

/// Without a compiler nothing can be judged: the packs stay, even with a fault, and their shaders are marked. A shader
/// the game does without is no failure either.
#[test]
fn a_missing_compiler_or_an_optional_shader_keeps_the_packs() {
    let g = SmallGame::new("kept");
    let bad = g.assets(&[g.pack("bad", REFUSED_SHADER)]);
    let (shaders, ()) = judged_beside(&bad, |_| Err(Unjudged::NoCompiler), || Some(())).expect("kept");
    let shaders = shaders.expect("shaders of the pack");
    assert_eq!(shaders.unjudged, Some(Unjudged::NoCompiler));
    assert_eq!(shaders.to_string(), "shaders of packs: 1 programs and 0 screen effects replaced by bad (not judged)");

    let optional = |_: &Replaced| {
        Ok(Verdict { optional_refused: vec![("wireframe".into(), "mistake".into())], ..Default::default() })
    };
    let (shaders, ()) = judged_beside(&bad, optional, || Some(())).expect("kept");
    assert_eq!(shaders.expect("shaders of the pack").unjudged, None);
}

/// Packs without shaders, and none at all: no judge, no thread (the resources are loaded on this one either way), and
/// the game is not compared. A load that fails for another reason stays failed, with or without shaders.
#[test]
fn packs_without_shaders_are_not_judged() {
    let g = SmallGame::new("none");
    let textures = g.pack("textures", &[("assets/minecraft/textures/block/x.png", "x")]);
    // Never opened: there is no archive at this place.
    let closed = |packs: &[PathBuf]| Assets::lazy(Path::new("no such game.jar"), packs, None);
    for packs in [vec![], vec![textures]] {
        assert!(!rc_pack_shaders::may_replace(&closed(&packs)));
        assert!(matches!(judged_beside(&closed(&packs), never, || Some(5)), Some((None, 5))));
        assert!(judged_beside(&closed(&packs), never, || None::<()>).is_none());
    }
    let good = g.assets(&[g.pack("good", GOOD_SHADER)]);
    assert!(judged_beside(&good, |_| Ok(Verdict::default()), || None::<()>).is_none(), "failed fonts");
}

/// The installed game, if its compiler is there too.
pub(crate) fn installed() -> Option<Install> {
    let install = need(rc_data::locate(VERSION).ok(), "26.3 installation")?;
    need(Judge::open(&install), "compiler of the installed game")?;
    Some(install)
}

pub(crate) fn over(install: &Install, pack: &Path) -> Assets {
    Assets::for_install(&install.client_jar, &[pack.to_owned()], None).expect("game and pack")
}

/// The witness pack of the drawing tests: every shader of the game with one comment more, every effect with one empty
/// line more. It takes the path of the packs for a drawing that must not change.
pub(crate) fn witness_pack(install: &Install, test: &str) -> PathBuf {
    let game = Assets::for_install(&install.client_jar, &[], None).expect("game");
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-witness-pack-{test}")));
    let folders = [("shaders", "sh"), ("shaders", ".glsl"), ("post_effect", ".json")];
    for path in folders.iter().flat_map(|(dir, end)| game.list(&format!("assets/minecraft/{dir}/"), end)) {
        let more = if path.ends_with(".json") { "\n" } else { "\n// witness\n" };
        let text = String::from_utf8(game.read(&path).expect("file of the game")).expect("text");
        write(&pack, &[(&path, &(text + more))]);
    }
    pack
}

/// The witness pack replaces every program and every effect of the game, and the game accepts it.
#[test]
fn the_witness_pack_is_accepted() {
    let Some(install) = installed() else { return };
    let assets = over(&install, &witness_pack(&install, "accepted"));
    let judge = |replaced: &_| verdict_of_the_game(&install, replaced);
    let (shaders, ()) = judged_beside(&assets, judge, || Some(())).expect("accepted");
    let shaders = shaders.expect("everything replaced");
    assert_eq!(shaders.unjudged, None);
    let Replaced { sources, programs, chains, .. } = &shaders.replaced;
    assert_eq!((programs.len(), chains.len()), (72, 5));
    assert!(programs.iter().eq(sources.programs.keys()) && chains.iter().eq(sources.chains.keys()));
}

/// The game compiles what it draws improved transparency with whether the option is on or not: a fault only met there
/// fails the load, and by the real path of a load, fonts and models included.
#[test]
fn a_fault_under_improved_transparency_fails_the_load() {
    let Some(install) = installed() else { return };
    let path = "assets/minecraft/shaders/core/terrain.fsh";
    let game = Assets::for_install(&install.client_jar, &[], None).expect("game");
    let text = String::from_utf8(game.read(path).expect("terrain")).expect("text");
    let g = SmallGame::new("transparency");
    let pack = g.pack("fault", &[(path, &format!("{text}\n#ifdef OIT\nmistake\n#endif\n"))]);

    let replaced = rc_pack_shaders::scan(&over(&install, &pack)).expect("terrain replaced");
    let verdict = verdict_of_the_game(&install, &replaced).expect("compiler");
    let table = rc_data::shader_table(VERSION).expect("pipelines");
    let transparent = table
        .pipelines
        .iter()
        .filter(|p| p.fragment == "minecraft:core/terrain" && p.defines.iter().any(|(name, _)| name == "OIT"));
    let expected: Vec<&str> = transparent.map(|p| p.name.as_str()).collect();
    assert!(!expected.is_empty());
    assert_eq!(verdict.refused.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), expected);

    let data = Arc::new(rc_data::load_or_prepare(VERSION, |_| {}).expect("26.3 data"));
    let options = crate::resources::LoadOptions {
        lang: crate::resources::LanguageToLoad { code: "en_us", in_use: None },
        atlases: super::atlas::settings(&Default::default(), 16384),
    };
    let loaded = crate::resources::load(&data, &[pack], &options, &Default::default(), &mut |_| {});
    assert!(loaded.is_none(), "loaded with a refused shader");
}
