//! What packs replace among the game's shaders and effects, on a small game of our own; the last test
//! uses the installed game.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use rc_assets::source::{Assets, Source};

use crate::{Chain, InputSource, Program, Replaced, Stage, Target, Uniform, include, scan};

type Files<'a> = &'a [(&'a str, &'a str)];

const CORE: &str = "assets/minecraft/shaders/core/";
const INVERT: &str = "assets/minecraft/post_effect/invert.json";

/// A game with: `a` including `one` (which includes `two`), `b` including `two`, `c` alone, and one effect drawn by
/// `a` and `c`.
const GAME: Files<'static> = &[
    ("assets/minecraft/shaders/core/a.vsh", "#version 330\n#include <minecraft:one.glsl>\nvoid main() {}\n"),
    ("assets/minecraft/shaders/core/a.fsh", "#version 330\nvoid main() {}\n"),
    ("assets/minecraft/shaders/core/b.fsh", "#version 330\n  #  include \"two.glsl\"\nvoid main() {}\n"),
    ("assets/minecraft/shaders/core/c.fsh", "#version 330\nvoid main() {}\n"),
    ("assets/minecraft/shaders/include/one.glsl", "#include <two.glsl>\nfloat one() { return two(); }\n"),
    ("assets/minecraft/shaders/include/two.glsl", "float two() { return 2.0; }\n"),
    (INVERT, r#"{"passes":[{"vertex_shader":"core/a","fragment_shader":"core/c","output":"main"}]}"#),
    ("assets/minecraft/textures/block/x.png", "x"),
];

fn folder(name: &str, files: Files<'_>) -> PathBuf {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-{name}")));
    std::fs::create_dir_all(&root).expect("folder");
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, text).expect("write");
    }
    root
}

fn archive(path: &Path, files: Files<'_>) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).expect("zip"));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).expect("entry");
        zip.write_all(text.as_bytes()).expect("content");
    }
    zip.finish().expect("zip");
}

/// `packs` (top first) over the small game.
pub(crate) fn stack(test: &str, packs: &[Files<'_>]) -> Assets {
    let mut sources: Vec<Source> = packs
        .iter()
        .enumerate()
        .map(|(i, files)| Source::dir(&folder(&format!("{test}-{i}"), files)).as_pack())
        .collect();
    sources.push(Source::dir(&folder(&format!("{test}-game"), GAME)));
    Assets::new(sources)
}

fn replaced(test: &str, packs: &[Files<'_>]) -> Replaced {
    scan(&stack(test, packs)).expect("something replaced")
}

/// `a.vsh b.fsh`: program names, `minecraft:core/` left out.
fn names(programs: &BTreeSet<Program>) -> String {
    let name = |p: &Program| {
        let id = p.id.strip_prefix("minecraft:core/").unwrap_or(&p.id);
        format!("{id}.{}", if p.stage == Stage::Vertex { "vsh" } else { "fsh" })
    };
    programs.iter().map(name).collect::<Vec<_>>().join(" ")
}

fn ids(chains: &BTreeSet<String>) -> String {
    chains.iter().cloned().collect::<Vec<_>>().join(" ")
}

/// The text of the game's file at `path` followed by a comment.
fn commented(path: &str) -> String {
    let (_, text) = GAME.iter().find(|(p, _)| *p == path).expect("file of the game");
    format!("{text}// changed\n")
}

/// Without a shader in the packs the answer comes from their file lists: the game's archive, here put in
/// place only afterwards, has not been opened (a failed opening is remembered).
#[test]
fn packs_without_shaders_leave_the_game_closed() {
    let root = folder("closed", &[]);
    let jar = root.join("game.jar");
    let textures =
        folder("closed-pack", &[("assets/minecraft/textures/block/x.png", "y"), ("assets/shaders/a.txt", "")]);
    let zipped = root.join("pack.zip");
    archive(&zipped, &[("assets/minecraft/textures/block/x.png", "y"), ("shaders/a.vsh", "outside of assets")]);
    let assets = Assets::lazy(&jar, &[textures, zipped], None);
    assert_eq!(scan(&assets), None);
    assert_eq!(scan(&Assets::lazy(&jar, &[], None)), None, "no pack");
    archive(&jar, GAME);
    assert!(assets.read(INVERT).is_some(), "the archive had been opened by the scan");
}

/// A pack that carries the game's files unchanged, or files the game never reads, costs nothing.
#[test]
fn identical_and_unread_files_replace_nothing() {
    assert_eq!(scan(&stack("identical", &[GAME])), None);
    let unread: Files<'_> = &[
        ("assets/minecraft/shaders/core/a.json", "{}"),
        ("assets/minecraft/shaders/core/A.vsh", "upper case"),
        ("assets/Mine/shaders/core/a.vsh", "upper case"),
        ("assets/minecraft/shaders/core/one.glsl", "not an include"),
        ("assets/minecraft/shaders/include/unused.glsl", "nobody asks for it"),
        ("assets/minecraft/post_effect/readme.txt", ""),
    ];
    assert_eq!(scan(&stack("unread", &[unread])), None);
}

/// An include alone: every program that asks for it, directly or through another include, and the effects
/// drawn by them. The rest of the game is left alone.
#[test]
fn an_include_marks_all_its_users() {
    let two = "assets/minecraft/shaders/include/two.glsl";
    let r = replaced("include-two", &[&[(two, &commented(two))]]);
    assert_eq!(names(&r.programs), "a.vsh b.fsh");
    assert_eq!(ids(&r.chains), "minecraft:invert", "its vertex program changes");
    assert_eq!(r.refused, None);
    let one = "assets/minecraft/shaders/include/one.glsl";
    let r = replaced("include-one", &[&[(one, &commented(one))]]);
    assert_eq!(names(&r.programs), "a.vsh");
    // With the game's own files around, only the changed one counts.
    let changed = commented(two);
    let mut pack = GAME.to_vec();
    pack.iter_mut().filter(|(p, _)| *p == two).for_each(|(_, text)| *text = &changed);
    assert_eq!(names(&replaced("include-among", &[&pack]).programs), "a.vsh b.fsh");
}

/// A program alone; the include it stops asking for no longer matters.
#[test]
fn a_program_alone() {
    let r = replaced("program", &[&[(&format!("{CORE}c.fsh"), "void main() { discard; }")]]);
    assert_eq!((names(&r.programs).as_str(), ids(&r.chains).as_str()), ("c.fsh", "minecraft:invert"));
    let c = Program { id: "minecraft:core/c".into(), stage: Stage::Fragment };
    assert_eq!(r.sources.programs[&c], "void main() { discard; }");
    let r = replaced("program-b", &[&[(&format!("{CORE}b.fsh"), "void main() {}")]]);
    assert_eq!((names(&r.programs).as_str(), ids(&r.chains).as_str()), ("b.fsh", ""));
}

/// Another namespace: its programs, includes and effects exist beside the game's, and a name without a
/// namespace means the game's.
#[test]
fn other_namespaces() {
    let pack: Files<'_> = &[
        ("assets/mine/shaders/post/glow.fsh", "#include <mine:lib/glow.glsl>\n#include <one.glsl>\n"),
        ("assets/mine/shaders/include/lib/glow.glsl", "float glow;"),
        ("assets/mine/shaders/include/one.glsl", "float other;"),
        (
            "assets/mine/post_effect/glow.json",
            r#"{"passes":[{"vertex_shader":"core/c","fragment_shader":"mine:post/glow","output":"main"}]}"#,
        ),
    ];
    let r = replaced("namespace", &[pack]);
    assert_eq!((names(&r.programs).as_str(), ids(&r.chains).as_str()), ("mine:post/glow.fsh", "mine:glow"));
    assert_eq!(r.sources.include("mine:lib/glow.glsl"), Some("float glow;"));
    assert_eq!(r.sources.include("mine:one.glsl"), Some("float other;"));
    assert_eq!(r.sources.include("one.glsl"), r.sources.include("minecraft:one.glsl"));
    assert!(r.sources.include(":one.glsl").is_some_and(|t| t.contains("two()")), "empty namespace: the game's");
    for absent in ["one", "mine:glow.glsl", "../core/a.vsh", "Mine:one.glsl", "mine:lib:glow.glsl", ""] {
        assert_eq!(r.sources.include(absent), None, "{absent}");
    }
}

/// Includes that ask for each other, or for themselves: the search ends.
#[test]
fn includes_in_a_loop() {
    let pack: Files<'_> = &[
        ("assets/minecraft/shaders/include/two.glsl", "#include <minecraft:one.glsl>\n#include <two.glsl>\n"),
        ("assets/minecraft/shaders/include/self.glsl", "#include <self.glsl>\n"),
    ];
    assert_eq!(names(&replaced("loop", &[pack]).programs), "a.vsh b.fsh");
}

/// The filter of a pack hides the game's files: programs without a text, users of a missing include, effects that
/// no longer exist. No `shaders` folder in that pack.
#[test]
fn a_filter_hides_the_game_files() {
    let meta = |block: &str| format!(r#"{{"pack":{{"description":"t"}},"filter":{{"block":[{block}]}}}}"#);
    let hide = |test: &str, block: &str| replaced(test, &[&[("pack.mcmeta", &meta(block))]]);
    let r = hide("filter-program", r#"{"namespace":"minecraft","path":"core/a\\.vsh$"}"#);
    assert_eq!(names(&r.programs), "a.vsh");
    assert!(!r.sources.programs.contains_key(r.programs.first().expect("a.vsh")));
    assert_eq!(ids(&r.chains), "minecraft:invert");
    let r = hide("filter-include", r#"{"path":"shaders/include/two"}"#);
    assert_eq!((names(&r.programs).as_str(), r.sources.include("two.glsl")), ("a.vsh b.fsh", None));
    let r = hide("filter-effect", r#"{"path":"post_effect/"}"#);
    assert_eq!((names(&r.programs).as_str(), ids(&r.chains).as_str()), ("", "minecraft:invert"));
    assert!(r.sources.chains.is_empty());
    // A filter on something else, or on another namespace.
    for block in [r#"{"path":"textures/"}"#, r#"{"namespace":"^mine$"}"#] {
        assert_eq!(scan(&stack("filter-other", &[&[("pack.mcmeta", &meta(block))]])), None, "{block}");
    }
}

/// An effect that cannot be read does not exist, and hides the one of the game below it.
#[test]
fn an_unreadable_effect_does_not_exist() {
    let without_output = r#"{"passes":[{"vertex_shader":"core/a","fragment_shader":"core/c"}]}"#;
    for (test, text) in [("effect-json", "{"), ("effect-field", without_output)] {
        let r = replaced(test, &[&[(INVERT, text)]]);
        assert_eq!((names(&r.programs).as_str(), ids(&r.chains).as_str()), ("", "minecraft:invert"));
        assert!(r.sources.chains.is_empty(), "{test}");
    }
}

/// A damaged file of a pack is missing for the game too: the one below does not take its place.
#[test]
fn a_damaged_file_is_missing() {
    let root = folder("damaged", &[]);
    let (pack, jar) = (root.join("pack.zip"), root.join("game.jar"));
    archive(&jar, GAME);
    archive(&pack, &[(&format!("{CORE}c.fsh"), "void main() { discard; }")]);
    let mut bytes = std::fs::read(&pack).expect("archive");
    let content = 30 + usize::from(bytes[26]) + usize::from(bytes[28]);
    bytes[content] = 7; // A kind of compressed block that does not exist.
    std::fs::write(&pack, bytes).expect("archive");
    let r = scan(&Assets::for_install(&jar, &[pack], None).expect("archives")).expect("replaced");
    assert_eq!(names(&r.programs), "c.fsh");
    assert!(!r.sources.programs.contains_key(r.programs.first().expect("c.fsh")));
}

/// The top pack wins file by file, its overlays first; each pack answers for what it decides.
#[test]
fn packs_are_told_apart() {
    let meta = r#"{"pack":{"description":"t","min_format":104,"max_format":104},
        "overlays":{"entries":[{"directory":"over","min_format":104,"max_format":104}]}}"#;
    let c = format!("{CORE}c.fsh");
    let top: Files<'_> =
        &[("pack.mcmeta", meta), (&c, "root"), ("over/assets/minecraft/shaders/core/c.fsh", "overlay")];
    let middle: Files<'_> = &[("assets/minecraft/textures/block/x.png", "y")];
    let two = "assets/minecraft/shaders/include/two.glsl";
    let bottom: Files<'_> = &[(&c, "hidden by the top pack"), (two, "float two;")];
    let assets = stack("apart", &[top, middle, bottom]);
    let r = scan(&assets).expect("replaced");
    assert_eq!(names(&r.programs), "a.vsh b.fsh c.fsh");
    let program = Program { id: "minecraft:core/c".into(), stage: Stage::Fragment };
    assert_eq!(r.sources.programs[&program], "overlay");
    let packs: Vec<(&Path, String)> = r.by_pack.iter().map(|p| (p.path.as_path(), names(&p.programs))).collect();
    let [top, _, bottom, _] = assets.sources() else { panic!("three packs and the game") };
    assert_eq!(packs, [(top.path(), "c.fsh".to_owned()), (bottom.path(), "a.vsh b.fsh".to_owned())]);
    // Both programs of the effect: one from each pack.
    assert!(r.by_pack.iter().all(|p| ids(&p.chains) == "minecraft:invert"));
}

/// The game cuts one character after `shaders/include`, whichever it is.
#[test]
fn include_names_the_game_cannot_sort() {
    let r = replaced("name-twice", &[&[("assets/minecraft/shaders/include-two.glsl", "float two;")]]);
    assert!(r.refused.is_some_and(|why| why.contains("minecraft:two.glsl")), "same name as the game's include");
    let r = replaced("name-short", &[&[("assets/minecraft/shaders/include.glsl", "")]]);
    assert!(r.refused.is_some_and(|why| why.contains("shaders/include.glsl")));
    let c = format!("{CORE}c.fsh");
    let r = replaced("name-odd", &[&[("assets/minecraft/shaders/includes/x.glsl", "odd"), (&c, "#include </x.glsl>")]]);
    assert_eq!((r.sources.include("minecraft:/x.glsl"), r.refused), (Some("odd"), None));
}

/// The digest of a pack follows its shaders and nothing else: not its name, its other files, its
/// container, or the packs around it.
#[test]
fn digests() {
    let c = format!("{CORE}c.fsh");
    let one: Files<'_> = &[(&c, "one"), ("assets/minecraft/textures/block/x.png", "y")];
    let two: Files<'_> = &[(&c, "two")];
    let a = replaced("digest-a", &[one]);
    let b = replaced("digest-b", &[&one[..1]]);
    assert_eq!((a.digest, a.by_pack[0].digest), (b.digest, b.by_pack[0].digest));
    let root = folder("digest-zip", &[]);
    archive(&root.join("pack.zip"), one);
    archive(&root.join("game.jar"), GAME);
    let zipped = Assets::for_install(&root.join("game.jar"), &[root.join("pack.zip")], None).expect("archives");
    let z = scan(&zipped).expect("replaced");
    assert_eq!((z.digest, z.by_pack[0].digest, &z.programs), (a.digest, a.by_pack[0].digest, &a.programs));
    let other = replaced("digest-other", &[two]);
    assert_ne!(other.digest, a.digest);
    assert_ne!(other.by_pack[0].digest, a.by_pack[0].digest);
    let both = replaced("digest-both", &[two, &[("assets/minecraft/shaders/core/b.fsh", "b")]]);
    assert_eq!(both.by_pack[0].digest, other.by_pack[0].digest);
    assert_ne!(both.digest, other.digest);
}

#[test]
fn include_lines() {
    let text = "#include <minecraft:a.glsl>\n  # /* why */ include \"b.glsl\" // tail\n#include<mine:c/d.glsl>\r\n\
        #incl\\\nude <e.glsl>\n#include <Bad.glsl>\n#include NAME\n#includes\n#if 0\n#include\t<f.glsl>\n#endif\n#include <open";
    assert_eq!(
        include::includes(text),
        ["minecraft:a.glsl", "minecraft:b.glsl", "mine:c/d.glsl", "minecraft:e.glsl", "minecraft:f.glsl"]
    );
}

/// Every field of an effect, with its default.
#[test]
fn effects_are_read_like_the_game() {
    let text = r#"{
        "targets": {"swap": {}, "mine:big": {"width": 1024, "height": 2.9, "persistent": true, "clear_color": 4294967295},
            "red": {"width": null, "clear_color": [1, 0.5, 0, 1]}},
        "passes": [{
            "vertex_shader": "core/screenquad", "fragment_shader": "mine:post/x", "output": "swap",
            "inputs": [{"sampler_name": "In", "target": "main", "use_depth_buffer": true, "bilinear": true},
                {"sampler_name": "Noise", "location": "mine:noise", "width": 64, "height": 32}],
            "uniforms": {"Config": [{"name": "ignored", "type": "int", "value": 3}, {"type": "ivec3", "value": [1, 2, 3]},
                {"type": "float", "value": 1}, {"type": "vec2", "value": [1, 2]}, {"type": "vec3", "value": [1, 2, 3]},
                {"type": "vec4", "value": [1, 2, 3, 4]},
                {"type": "matrix4x4", "value": [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]}], "Empty": []}
        }, {"vertex_shader": "a", "fragment_shader": "b", "output": "main", "inputs": null}]
    }"#;
    let chain = Chain::parse(&format!("\u{feff}{text}")).expect("effect");
    let target = |width, height, persistent, clear_color| Target { width, height, persistent, clear_color };
    assert_eq!(chain.targets["minecraft:swap"], target(None, None, false, 0));
    assert_eq!(chain.targets["mine:big"], target(Some(1024), Some(2), true, -1));
    assert_eq!(chain.targets["minecraft:red"], target(None, None, false, 0xffff_7f00_u32 as i32));
    let [first, second] = chain.passes.as_slice() else { panic!("two passes") };
    assert_eq!((first.vertex.as_str(), first.output.as_str()), ("minecraft:core/screenquad", "minecraft:swap"));
    assert_eq!(first.inputs[0].source, InputSource::Target { id: "minecraft:main".into(), depth: true });
    assert_eq!((first.inputs[0].bilinear, first.inputs[1].bilinear), (true, false));
    let noise = InputSource::Texture { location: "mine:noise".into(), width: 64, height: 32 };
    assert_eq!((first.inputs[1].sampler.as_str(), &first.inputs[1].source), ("Noise", &noise));
    let values = &first.uniforms["Config"];
    assert_eq!(values[..3], [Uniform::Int(3), Uniform::IVec3([1, 2, 3]), Uniform::Float(1.0)]);
    assert_eq!(
        values[3..6],
        [Uniform::Vec2([1.0, 2.0]), Uniform::Vec3([1.0, 2.0, 3.0]), Uniform::Vec4([1.0, 2.0, 3.0, 4.0]),]
    );
    assert_eq!(values[6], Uniform::Mat4(std::array::from_fn(|i| i as f32)));
    assert!(first.uniforms["Empty"].is_empty());
    assert!(second.inputs.is_empty() && second.uniforms.is_empty());
    assert_eq!(
        Chain::parse("{}"),
        Some(Chain { targets: Default::default(), passes: vec![] }),
        "an effect that does nothing"
    );
}

/// One wrong field refuses the whole effect.
#[test]
fn effects_the_game_refuses() {
    let pass =
        |more: &str| format!(r#"{{"passes":[{{"vertex_shader":"a","fragment_shader":"b","output":"main"{more}}}]}}"#);
    assert!(Chain::parse(&pass("")).is_some());
    let input = |fields: &str| pass(&format!(r#","inputs":[{{"sampler_name":"In",{fields}}}]"#));
    assert!(
        Chain::parse(&input(r#""target":"main","location":"x""#)).is_some(),
        "a texture without its size is an image"
    );
    let value = |v: &str| pass(&format!(r#","uniforms":{{"C":[{v}]}}"#));
    for text in [
        "".to_owned(),
        "null".to_owned(),
        "[]".to_owned(),
        "{} {}".to_owned(),
        "{'passes':[]}".to_owned(),
        r#"{"passes":{}}"#.to_owned(),
        r#"{"targets":{"swap":{},"minecraft:swap":{}}}"#.to_owned(),
        r#"{"targets":{"Swap":{}}}"#.to_owned(),
        r#"{"targets":{"swap":null}}"#.to_owned(),
        r#"{"targets":{"swap":{"width":0}}}"#.to_owned(),
        r#"{"targets":{"swap":{"persistent":1}}}"#.to_owned(),
        r#"{"targets":{"swap":{"clear_color":[1,1,1]}}}"#.to_owned(),
        r#"{"passes":[{"vertex_shader":"a","fragment_shader":"b"}]}"#.to_owned(),
        r#"{"passes":[{"vertex_shader":"a b","fragment_shader":"b","output":"main"}]}"#.to_owned(),
        input(r#""width":1"#),
        input(r#""location":"x","width":1,"height":0"#),
        input(r#""location":"x","width":1,"height":1,"target":"main""#),
        input(r#""target":"main","bilinear":"yes""#),
        input(r#""target":"main"},{"sampler_name":"In","target":"swap""#),
        value(r#"{"type":"int"}"#),
        value(r#"{"type":"int","value":true}"#),
        value(r#"{"type":"mat4","value":1}"#),
        value(r#"{"type":"vec3","value":[1,2]}"#),
        value(r#"{"type":"vec3","value":[1,2,3,4]}"#),
        value(r#"{"type":"ivec3","value":[1,2,"3"]}"#),
        pass(r#","uniforms":{"C":null}"#),
    ] {
        assert_eq!(Chain::parse(&text), None, "{text}");
    }
}

/// The installed game: a pack with a changed fog include replaces the programs that include it, found
/// here another way (none of the game's includes asks for it), and all the effects are readable.
#[test]
fn a_fog_include_over_the_installed_game() {
    let Some(install) = rc_testdata::need(rc_data::locate(rc_data::game::VERSION).ok(), "game installation") else { return };
    let game = Assets::for_install(&install.client_jar, &[], None).expect("game");
    let fog = "assets/minecraft/shaders/include/fog.glsl";
    let read = |path: &str| String::from_utf8(game.read(path).expect("file of the game")).expect("text");
    let users: BTreeSet<String> = game
        .list("assets/minecraft/shaders/", "sh")
        .into_iter()
        .filter(|path| read(path).lines().any(|line| line == "#include <minecraft:fog.glsl>"))
        .collect();
    assert_eq!(users.len(), 35);
    let pack = folder("fog", &[(fog, &(read(fog) + "// changed\n"))]);
    let assets = Assets::for_install(&install.client_jar, &[pack], None).expect("game and pack");
    let r = scan(&assets).expect("replaced");
    let file = |p: &Program| {
        let extension = if p.stage == Stage::Vertex { "vsh" } else { "fsh" };
        format!("assets/minecraft/shaders/{}.{extension}", p.id.trim_start_matches("minecraft:"))
    };
    assert_eq!(r.programs.iter().map(file).collect::<BTreeSet<_>>(), users);
    let effects: Vec<&str> = r.sources.chains.keys().map(String::as_str).collect();
    assert_eq!(effects, ["blur", "creeper", "entity_outline", "invert", "spider"].map(|id| format!("minecraft:{id}")));
    // Every stage of the game's jar: 66 of its own programs and 9 of its screen effects.
    assert_eq!((r.sources.programs.len(), r.chains.len(), r.refused), (75, 0, None));
}
