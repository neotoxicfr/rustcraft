//! What the player is told of the shaders of the packs, and how often.

use std::collections::BTreeSet;
use std::path::PathBuf;

use rc_pack_shaders::{Chain, Program, Replaced, Sources, Stage};
use rc_testdata::{VERSION, need};

use super::*;
use crate::gui::tests_opt;
use crate::pack_shaders::tests::{GOOD_SHADER, SmallGame, witness_pack, write};

fn pack(path: &str, programs: &[&str], chains: &[&str]) -> PackShaders {
    let program = |id: &&str| Program { id: (*id).to_owned(), stage: Stage::Fragment };
    PackShaders {
        path: path.into(),
        digest: [path.len() as u8; 20],
        programs: programs.iter().map(program).collect(),
        chains: chains.iter().map(|id| (*id).to_owned()).collect(),
    }
}

/// `by_pack` top first, over a game with one effect of a pack that can be read, `mine:good`.
fn shaders(by_pack: Vec<PackShaders>, unjudged: Option<Unjudged>) -> PackShaderSources {
    let mut sources = Sources::default();
    sources.chains.insert("mine:good".into(), Chain { targets: Default::default(), passes: Vec::new() });
    let replaced = Replaced {
        sources,
        programs: Default::default(),
        chains: Default::default(),
        refused: None,
        digest: [0; 20],
        by_pack,
    };
    PackShaderSources { replaced, unjudged, left_out: Default::default() }
}

/// The families a pack replaces, with those Rustcraft draws the way of the packs, give what to say.
#[test]
fn each_family_has_its_case() {
    const EVERYTHING: &[&str] = &["terrain", "text", "lightmap", "sky", "screentriangle", EFFECTS];
    let of = |programs: &[&str], chains: &[&str], unjudged: Option<Unjudged>, drawn: &[&str]| {
        let s = shaders(vec![pack("p", programs, chains)], unjudged);
        case(&s, &s.replaced.by_pack[0], drawn)
    };
    let (terrain, text) = ("minecraft:core/terrain", "minecraft:core/text");
    assert_eq!(of(&[terrain, text], &[], None, EVERYTHING), Some(Case::Terrain));
    assert_eq!(of(&[text], &[], None, EVERYTHING), Some(Case::Slower));
    // No noticeable cost: nothing to say.
    let free =
        ["minecraft:core/lightmap", "minecraft:core/sky", "minecraft:core/screentriangle", "minecraft:post/invert"];
    assert_eq!(of(&free, &["minecraft:invert", "mine:good"], None, EVERYTHING), None);
    // Not all of it is drawn.
    assert_eq!(of(&[terrain, text], &[], None, &["terrain"]), Some(Case::PartlyIgnored));
    for (program, case) in [
        (terrain, Some(Case::Terrain)),
        // The composition of improved transparency is drawn with it too.
        (free[2], None),
        ("minecraft:core/oit_composite", Some(Case::Slower)),
        // Drawn with in part.
        ("minecraft:core/position_color", Some(Case::PartlyIgnored)),
    ] {
        assert_eq!(of(&[program], &[], None, DRAWN), case, "{program}");
        // The compiler is there, so the player is not told to look for it.
        for (why, case) in [(Unjudged::NoCompiler, Case::NoCompiler), (Unjudged::NoPipelines, Case::PartlyIgnored)] {
            assert_eq!(of(&[program], &[], Some(why), EVERYTHING), Some(case), "{program}");
        }
    }
    // The text is drawn, slower than ours.
    assert_eq!(of(&[text], &["mine:good"], None, DRAWN), Some(Case::Slower));
    // The effects are drawn, those of the pack and those it hides from the game.
    assert_eq!(of(&["minecraft:post/invert"], &["mine:good", "minecraft:invert"], None, DRAWN), None);
    // One of those drawn, that the card refuses.
    let mut refused = shaders(vec![pack("p", &free[..2], &[])], None);
    assert_eq!(case(&refused, &refused.replaced.by_pack[0], DRAWN), None);
    refused.left_out.insert(free[1].to_owned());
    assert_eq!(case(&refused, &refused.replaced.by_pack[0], DRAWN), Some(Case::PartlyIgnored));
    // So are those with a moment of their own, and the full-screen copies. They were said to be ignored.
    let copies = ["blit_depth_bounds", "blit_screen", "integrate_depth"].map(|name| format!("minecraft:core/{name}"));
    let copies = copies.each_ref().map(String::as_str);
    assert_eq!(of(&copies, &["minecraft:blur", "minecraft:entity_outline"], None, DRAWN), None);
    // The entities are too, slower than ours; the terrain takes memory besides.
    let entities = ["entity", "glint", "rendertype_entity_shadow", "rendertype_outline", "rendertype_water_mask"];
    for name in entities.map(|name| format!("minecraft:core/{name}")) {
        assert_ne!(of(&[&name], &[], None, DRAWN), Some(Case::PartlyIgnored), "{name}");
    }
    assert_eq!(of(&["minecraft:core/entity"], &[], None, DRAWN), Some(Case::Slower));
    assert_eq!(of(&["minecraft:core/entity", terrain], &[], None, DRAWN), Some(Case::Terrain));
    // Unless this engine cannot draw with one.
    let mut s = shaders(vec![pack("p", &copies, &[])], None);
    s.left_out.insert(copies[1].to_owned());
    assert_eq!(case(&s, &s.replaced.by_pack[0], DRAWN), Some(Case::PartlyIgnored));
    // The game does not show these either: left from another version, own to the pack, or unreadable.
    let unused =
        ["minecraft:core/rendertype_solid", "minecraft:core/position", "minecraft:post/mine", "mine:core/terrain"];
    for unjudged in [None, Some(Unjudged::NoCompiler), Some(Unjudged::NoPipelines)] {
        assert_eq!(of(&unused, &["mine:unreadable"], unjudged, DRAWN), None);
    }
}

/// The programs and the effects known here are exactly those the installed game draws with.
#[test]
fn the_programs_are_those_of_the_game() {
    let Some(install) = need(rc_data::locate(VERSION).ok(), "game installation") else { return };
    let table = rc_data::shader_table(VERSION).expect("pipelines");
    let used: BTreeSet<&str> = table.pipelines.iter().flat_map(|p| [&*p.vertex, &*p.fragment]).collect();
    let game = Assets::for_install(&install.client_jar, &[], None).expect("game");
    let ids = |folder: &str, end: &str| -> Vec<String> {
        let root = format!("assets/minecraft/{folder}/");
        let cut = |path: &String| path.strip_prefix(&root)?.strip_suffix(end).map(str::to_owned);
        game.list(&root, end).iter().filter_map(cut).collect()
    };
    let programs = [ids("shaders/core", ".vsh"), ids("shaders/core", ".fsh")].concat();
    assert!(programs.len() > 60);
    for name in &programs {
        assert_eq!(case_of(name, &[]).is_some(), used.contains(&*format!("minecraft:core/{name}")), "{name}");
    }
    assert!(used.iter().all(|id| programs.iter().any(|name| *id == format!("minecraft:core/{name}"))));
    let mut effects = ids("post_effect", ".json");
    effects.sort();
    assert_eq!(effects.iter().map(|name| format!("minecraft:{name}")).collect::<Vec<_>>(), EFFECTS_OF_THE_GAME);
}

/// What the packs screen finds in the files of a pack, over the installed game.
#[test]
fn a_pack_is_looked_at_alone() {
    let Some(install) = need(rc_data::locate(VERSION).ok(), "game installation") else { return };
    if need(rc_pack_shaders::Judge::open(&install), "compiler of the installed game").is_none() {
        return;
    }
    assert_eq!(case_of_pack(&witness_pack(&install, "warning")), Some(Case::PartlyIgnored));
    let g = SmallGame::new("warning-alone");
    assert_eq!(case_of_pack(&g.pack("textures", &[("assets/minecraft/textures/block/x.png", "x")])), None);
    let old = g.pack("old", &[("assets/minecraft/shaders/core/rendertype_solid.fsh", "void main() {}\n")]);
    assert_eq!(case_of_pack(&old), None, "the game does not draw with it either");
    assert_eq!(case_of_pack(Path::new("no such pack.zip")), None);
    // The game refuses these: choosing them fails the load, our drawing does not take their place.
    assert_eq!(case_of_pack(&g.pack("faulty", crate::pack_shaders::tests::REFUSED_SHADER)), None);
    let twice = [("assets/minecraft/shaders/include-fog.glsl", "float fog() { return 1.0; }\n")];
    assert_eq!(case_of_pack(&g.pack("twice", &[&twice[..], GOOD_SHADER].concat())), None);
}

fn told(game: &SmallGame) -> PathBuf {
    game.pack("cache", &[]).join("told.txt")
}

/// A pack is spoken of once, by what its shaders contain: not again when loaded again, renamed or changed elsewhere;
/// again once they change. Of several, the top one is named and all are marked.
#[test]
fn a_pack_is_spoken_of_once() {
    let g = SmallGame::new("warning-once");
    let told = told(&g);
    let say = |packs: &[&PathBuf]| {
        let packs: Vec<PathBuf> = packs.iter().map(|p| (*p).clone()).collect();
        let (shaders, _) = g.load(&packs).expect("accepted");
        to_tell(&shaders.expect("shaders"), &told, DRAWN).map(|(case, path)| (case, path.to_owned()))
    };
    let first = g.pack("first", GOOD_SHADER);
    assert_eq!(say(&[&first]), Some((Case::PartlyIgnored, first.clone())));
    assert_eq!(say(&[&first]), None, "loaded again");
    let renamed = g.pack("renamed", GOOD_SHADER);
    write(&renamed, &[("assets/minecraft/textures/block/x.png", "x")]);
    assert_eq!(say(&[&renamed]), None, "same shaders");
    let fog = |text| [("assets/minecraft/shaders/include/fog.glsl", text)];
    write(&first, &fog("float fog() { return 0.5; }\n"));
    assert_eq!(say(&[&first]), Some((Case::PartlyIgnored, first.clone())), "other shaders");

    let top = g.pack("top", &fog("float fog() { return 0.1; }\n"));
    let text = |name, text| g.pack(name, &[("assets/minecraft/shaders/core/text.fsh", text)]);
    let below = text("below", "#include <fog.glsl>\nvoid main() { /* other */ }\n");
    assert_eq!(say(&[&top, &below]), Some((Case::PartlyIgnored, top.clone())));
    assert_eq!((say(&[&below]), say(&[&top])), (None, None), "both marked");
    // A pack told before does not hide the new one below it.
    let new = text("new", "#include <fog.glsl>\nvoid main() { /* new */ }\n");
    assert_eq!(say(&[&top, &new]), Some((Case::PartlyIgnored, new)));
}

/// The most serious case wins, whatever the place of its pack; a missing compiler is told at every load, and does not
/// count as having told of the pack.
#[test]
fn the_most_serious_case_is_told() {
    let g = SmallGame::new("warning-worst");
    let told = told(&g);
    let packs = || vec![pack("text", &["minecraft:core/text"], &[]), pack("ground", &["minecraft:core/terrain"], &[])];
    let drawn = &["terrain", "text"][..];
    for _ in 0..2 {
        assert_eq!(
            to_tell(&shaders(packs(), Some(Unjudged::NoCompiler)), &told, drawn),
            Some((Case::NoCompiler, Path::new("text")))
        );
    }
    assert!(!told.exists());
    let s = shaders(packs(), None);
    assert_eq!(to_tell(&s, &told, drawn), Some((Case::Terrain, Path::new("ground"))));
    let lines = format!("{} Slower\n{} Terrain\n", "04".repeat(20), "06".repeat(20));
    assert_eq!(std::fs::read_to_string(&told).expect("list"), lines);
    assert_eq!(to_tell(&s, &told, drawn), None);
    // Nothing to say of it: not marked either.
    let free = shaders(vec![pack("sky-only", &["minecraft:core/sky"], &[])], None);
    assert_eq!(to_tell(&free, &told, &["sky"]), None);
    assert_eq!(std::fs::read_to_string(&told).expect("list").lines().count(), 2);
}

/// A pack left out in part (here because the game's pipelines cannot be read) is spoken of again once its terrain is
/// drawn, then no more.
#[test]
fn a_pack_whose_case_changes_is_spoken_of_again() {
    let g = SmallGame::new("warning-case");
    let told = told(&g);
    let say = |unjudged, drawn: &[&str]| {
        let s = shaders(vec![pack("ground", &["minecraft:core/terrain"], &[])], unjudged);
        to_tell(&s, &told, drawn).map(|(case, _)| case)
    };
    assert_eq!(say(Some(Unjudged::NoPipelines), &["terrain"]), Some(Case::PartlyIgnored));
    assert_eq!(say(None, &[]), None);
    for once in [Some(Case::Terrain), None] {
        assert_eq!(say(None, DRAWN), once);
    }
}

const CASES: [Case; 4] = [Case::Slower, Case::Terrain, Case::PartlyIgnored, Case::NoCompiler];

/// French for the languages of France, Canada and Switzerland, English for all the others.
#[test]
fn the_sentences_follow_the_language() {
    let mine = Owner::Player("Mine".into());
    let all = |owner: &Owner, lang| CASES.map(|case| text(case, owner, lang));
    let french = all(&mine, "fr_fr");
    assert_eq!(french, [
        ("Pack avec shaders", "Mine remplace des shaders du jeu : l'affichage peut être plus lent tant qu'il est actif."),
        (
            "Shaders de terrain",
            "Mine remplace l'affichage du terrain : moins d'images par seconde et plus de mémoire tant qu'il est actif.",
        ),
        (
            "Shaders en partie ignorés",
            "Rustcraft ne sait pas afficher certains shaders de Mine. L'affichage normal les remplace.",
        ),
        (
            "Shaders ignorés",
            "Compilateur de shaders du jeu introuvable. Lance une fois Minecraft {VERSION} avec le lanceur officiel, puis \
             recharge les packs.",
        ),
    ]
    .map(|(title, message)| (title, message.replace("{VERSION}", VERSION))));
    let english = all(&mine, "en_us");
    assert_eq!(english, [
        ("Pack with shaders", "Mine replaces some of the game's shaders: rendering may be slower while it is on."),
        ("Terrain shaders", "Mine takes over terrain rendering: lower frame rate and more memory while it is on."),
        (
            "Some shaders ignored",
            "Rustcraft cannot display some of the shaders in Mine. Normal rendering is used instead.",
        ),
        (
            "Shaders ignored",
            "The game's shader compiler was not found. Run Minecraft {VERSION} once from the official launcher, then reload \
             the packs.",
        ),
    ]
    .map(|(title, message)| (title, message.replace("{VERSION}", VERSION))));
    assert_eq!((all(&mine, "fr_ca"), all(&mine, "fra_de")), (french, english));

    let ignored = |owner, lang| text(Case::PartlyIgnored, &owner, lang).1;
    assert!(ignored(Owner::Server, "fr_fr").contains("certains shaders du pack du serveur."));
    assert!(ignored(Owner::World, "fr_fr").contains("certains shaders du pack de ce monde."));
    assert!(ignored(Owner::Server, "en_us").contains("shaders in the server's pack."));
    let terrain = |owner, lang| text(Case::Terrain, &owner, lang).1;
    assert!(terrain(Owner::Server, "fr_fr").starts_with("Le pack du serveur remplace"));
    assert!(terrain(Owner::World, "en_us").starts_with("This world's pack takes over"));
}

/// In the game's font, whatever the pack is called: the title holds on one line, no word is cut, and the notification
/// finds a place (five slots of 32 pixels; it would wait for ever otherwise).
#[test]
fn the_sentences_fit_in_a_notification() {
    let Some(e) = tests_opt::env() else { return };
    let gui = tests_opt::gui(&e, tests_opt::ALL);
    let long = Owner::player(&Component::text(format!("{}.zip", "W".repeat(250))), &gui, &gui.lang);
    let Owner::Player(title) = &long else { unreachable!() };
    assert!(title.starts_with("WWWW") && title.ends_with("...") && title.len() < 40, "{title}");
    for (lang, owner) in ["fr_fr", "en_us"].iter().flat_map(|l| [&Owner::Server, &Owner::World, &long].map(|o| (l, o)))
    {
        for case in CASES {
            let (title, message) = text(case, owner, lang);
            assert_eq!(rc_text::wrap(&gui, &crate::gui::plain(title), 200.0).len(), 1, "{title}");
            let lines = rc_text::wrap(&gui, &crate::gui::plain(&message), 200.0);
            let joined: Vec<String> = lines.iter().map(|l| l.iter().map(|c| c.c).collect()).collect();
            assert_eq!(joined.join(" "), message, "cut word");
            assert!(20 + 12 * lines.len() <= 3 * 32, "{joined:?}");
        }
    }
}
