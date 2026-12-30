//! Verdict of the game on shaders: our own small programs and those of the installed game, judged by its compiler.
//! The search for the compiler and the reading of SPIR-V are tested without the game.

use std::collections::BTreeSet;
use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, OS};
use std::io::Write;
use std::path::{Path, PathBuf};

use rc_assets::source::Assets;
use rc_data::shader_table::{
    Attribute, Clouds, Component, Format, Pipeline, Reload, Resource as Given, ResourceKind, Topology, VertexBuffer,
};
use rc_data::{Install, ShaderTable};
use rc_testdata::{VERSION, need};
use sha1::{Digest, Sha1};

use crate::compiler::Library;
use crate::reflect::{Base, Interface, Kind, Module, Resource};
use crate::{Chain, Judge, Pass, Program, Replaced, Sources, Stage, library, reflect, scan};

pub(crate) fn judge() -> Option<Judge> {
    need(rc_data::locate(VERSION).ok().and_then(|install| Judge::open(&install)), "compiler of the installed game")
}

fn program(id: &str, stage: Stage) -> Program {
    Program { id: id.to_owned(), stage }
}

pub(crate) fn sources(vertex: &str, fragment: &str, includes: &[(&str, &str)]) -> Sources {
    let mut sources = Sources::default();
    sources.programs.insert(program("mine:v", Stage::Vertex), vertex.to_owned());
    sources.programs.insert(program("mine:f", Stage::Fragment), fragment.to_owned());
    sources.includes = includes.iter().map(|(id, text)| ((*id).to_owned(), (*text).to_owned())).collect();
    sources
}

/// Name, type and number of components of vertex data.
pub(crate) type Data<'a> = &'a [(&'a str, Component, u8)];

/// Draws with `mine:v` and `mine:f`, in a pass that gives its attachments 0 and 2. `resources`: `B` block, `T` image,
/// `I` attachment, `X`, `U` or `F` buffer of small, wide or floating texels, then the name.
pub(crate) fn pipeline(data: Data<'_>, resources: &[&str]) -> Pipeline {
    let attributes = data
        .iter()
        .map(|&(name, component, count)| Attribute {
            name: name.to_owned(),
            offset: 0,
            format: Format { component, count },
        })
        .collect();
    let resource = |text: &&str| Given {
        name: text[1..].to_owned(),
        kind: match text.as_bytes()[0] {
            b'B' => ResourceKind::UniformBlock,
            b'T' => ResourceKind::Texture,
            b'I' => ResourceKind::InputAttachment,
            b'U' => ResourceKind::TexelBuffer(Format { component: Component::Uint32, count: 4 }),
            b'F' => ResourceKind::TexelBuffer(Format { component: Component::Float32, count: 4 }),
            _ => ResourceKind::TexelBuffer(Format { component: Component::Sint8, count: 1 }),
        },
    };
    Pipeline {
        name: "mine:pipeline".into(),
        required: 1,
        vertex: "mine:v".into(),
        fragment: "mine:f".into(),
        defines: vec![],
        resources: resources.iter().map(resource).collect(),
        inputs: vec![true, false, true],
        vertex_buffers: vec![VertexBuffer { slot: 0, stride: 0, step_rate: 0, attributes }],
        targets: vec![],
        depth: None,
        cull: false,
        wireframe: false,
        topology: Topology::Triangles,
        push_constants: 0,
    }
}

/// `expected`: `yes`, or words of the reason of the refusal.
#[track_caller]
fn assert_verdict(name: &str, found: Result<(), String>, expected: &str) {
    match found {
        Ok(()) => assert_eq!(expected, "yes", "{name}: accepted"),
        Err(why) => assert!(expected != "yes" && why.contains(expected), "{name}: `{expected}` expected, found: {why}"),
    }
}

/// The installed game under a pack that has all its shaders, with one comment more in each.
pub(crate) fn game_under_a_copy(test: &str) -> Option<(ShaderTable, Replaced)> {
    let install = need(rc_data::locate(VERSION).ok(), "game installation")?;
    let table = need(rc_data::shader_table(VERSION).ok(), "pipelines of the installed game")?;
    let game = Assets::for_install(&install.client_jar, &[], None).expect("game");
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-copy-{test}")));
    for path in
        game.list("assets/minecraft/shaders/", "sh").into_iter().chain(game.list("assets/minecraft/shaders/", ".glsl"))
    {
        let file = pack.join(&path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        let text = [&game.read(&path).expect("shader")[..], b"\n// copy\n"].concat();
        std::fs::write(file, text).expect("write");
    }
    let assets = Assets::for_install(&install.client_jar, &[pack], None).expect("game and pack");
    Some((table, scan(&assets).expect("everything replaced")))
}

/// Passes of a screen effect, with the resources the game gives them.
pub(crate) fn passes(id: &str, chain: &Chain) -> Vec<Pipeline> {
    let one = |(i, pass): (usize, &Pass)| pass.pipeline(&format!("{id}/{i}"));
    chain.passes.iter().enumerate().map(one).collect()
}

/// Without any of the options, then with all of them.
const PLAIN: Reload = Reload { improved_transparency: false, improved_fog: false, multidraw: false, clouds: Clouds::Off };
const FULL: Reload = Reload { improved_transparency: true, improved_fog: true, multidraw: true, clouds: Clouds::Fancy };

/// Every pipeline and every pass of the game is accepted: none of our rules is stricter than the game's.
#[test]
fn the_shaders_of_the_game_are_accepted() {
    let (Some(judge), Some((table, copy))) = (judge(), game_under_a_copy("all")) else { return };
    let used: BTreeSet<Program> = table
        .pipelines
        .iter()
        .flat_map(|p| [program(&p.vertex, Stage::Vertex), program(&p.fragment, Stage::Fragment)])
        .collect();
    assert!(used.is_subset(&copy.programs), "a pipeline left out of the judgment");
    for reload in [PLAIN, FULL] {
        assert_eq!(judge.check(&table, &copy, reload), Default::default());
    }
    assert_eq!(table.pipelines.len(), 286);
    for pipeline in &table.pipelines {
        assert_verdict(&pipeline.name, judge.pipeline(pipeline, &copy.sources), "yes");
    }

    let passes: Vec<Pipeline> = copy.sources.chains.iter().flat_map(|(id, chain)| passes(id, chain)).collect();
    assert_eq!(passes.len(), 24);
    for pass in &passes {
        assert_verdict(&pass.name, judge.pipeline(pass, &copy.sources), "yes");
    }
    // `link` only compares the pushed constants with zero.
    assert!(table.pipelines.iter().all(|p| p.push_constants == 0), "the size of the pushed constants matters now");
}

/// Only the pipelines of a replaced program are judged, and among them only those that the options of the player ask
/// for. A mistake refuses those that use it, by name, and so does a program hidden by a pack.
#[test]
fn a_mistake_refuses_the_pipelines_that_use_it() {
    let (Some(judge), Some((table, mut pack))) = (judge(), game_under_a_copy("mistake")) else { return };
    let users = |program: &Program, reload| -> Vec<&str> {
        let users = table.pipelines.iter().filter(|p| p.fragment == program.id && p.required_by(reload));
        users.map(|p| p.game_name()).collect()
    };
    let names = |list: &[(String, String)]| list.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
    // Broken, but not marked as replaced: never looked at.
    let sky = program("minecraft:core/sky", Stage::Vertex);
    pack.sources.programs.insert(sky, "broken".into());

    let text = program("minecraft:core/text", Stage::Fragment);
    pack.programs = BTreeSet::from([text.clone()]);
    assert_eq!(judge.check(&table, &pack, FULL), Default::default());
    pack.sources.programs.get_mut(&text).expect("text").push_str("\nmistake");
    let verdict = judge.check(&table, &pack, FULL);
    assert_eq!(
        (verdict.refused.len(), names(&verdict.refused)),
        (20, users(&text, FULL).into_iter().map(Into::into).collect())
    );
    assert!(verdict.refused.iter().all(|(_, why)| why.starts_with("minecraft:core/text (Fragment): ")));

    pack.sources.programs.remove(&text);
    let verdict = judge.check(&table, &pack, PLAIN);
    assert_eq!(verdict.refused.len(), 8);
    assert_eq!(verdict.refused[0].1, "minecraft:core/text (Fragment): no such file");

    let terrain = program("minecraft:core/terrain", Stage::Fragment);
    pack.programs = BTreeSet::from([terrain.clone()]);
    pack.sources.programs.get_mut(&terrain).expect("terrain").push_str("\nmistake");
    for (reload, count) in [(PLAIN, 4), (FULL, 10)] {
        let verdict = judge.check(&table, &pack, reload);
        assert_eq!((verdict.refused.len(), names(&verdict.refused)), (count, users(&terrain, reload).into_iter().map(Into::into).collect()));
    }

    // A mistake that only the draws of improved transparency see: nothing without the option.
    let text = pack.sources.programs.get_mut(&terrain).expect("terrain");
    *text = text.replace("\nmistake", "\n#ifdef OIT_ACCUMULATE\nmistake\n#endif\n");
    let found = [PLAIN, FULL].map(|reload| names(&judge.check(&table, &pack, reload).refused));
    let accumulate = "minecraft:pipeline/oit_accumulate_terrain_translucent_improved_fog_with_clouds_multi_draw";
    assert_eq!(found, [vec![], vec![accumulate.to_owned(); 2]]);
}

/// Constructions the game's own shaders do not have, with a written verdict: `testdata/pack-cases.txt`.
#[test]
fn constructions_of_packs() {
    let Some(judge) = judge() else { return };
    let cases = cases();
    for (name, expected, pipeline, sources) in &cases {
        assert_verdict(name, judge.pipeline(pipeline, sources), expected);
    }
    assert_eq!(cases.len(), 72);
}

/// Name, verdict, pipeline and programs of each case.
pub(crate) fn cases() -> Vec<(&'static str, &'static str, Pipeline, Sources)> {
    let one = |case: &'static str| {
        let (title, body) = case.split_once('\n').expect("title");
        let (name, expected) = title.split_once(" | ").expect("verdict");
        let (head, main) = body.split_once("---\n").expect("body");
        let start = "#version 450\nlayout(location=0) in vec2 uv;\nlayout(location=0) out";
        let (vertex, fragment);
        if name.starts_with("[vertex]") {
            vertex = format!("{start} vec4 o;\n{head}void main(){{ gl_Position=vec4(uv,0,1);\n{main} }}\n");
            fragment = "#version 450\nvoid main(){}\n".to_owned();
        } else {
            // Gives `uv`, and at location 1 what the case may ask for.
            let q = if head.contains("flat in int q") { "flat out int q;" } else { "out vec2 q;" };
            vertex =
                format!("{start} vec2 v;\nlayout(location=1) {q}\nvoid main(){{ v=uv; gl_Position=vec4(uv,0,1); }}\n");
            fragment = format!("{start} vec4 o;\nuniform sampler2D T;\n{head}void main(){{\n{main} }}\n");
        }
        let s = if head.contains("samplerBuffer") { "FS" } else { "TS" };
        let pipeline = pipeline(&[("uv", Component::Float32, 2)], &["TT", "TC", s, "BB"]);
        (name, expected, pipeline, sources(&vertex, &fragment, &[]))
    };
    include_str!("../testdata/pack-cases.txt").split("=== ").skip(1).map(one).collect()
}

const VERSION_LINE: &str = "#version 450\n";

pub(crate) fn vertex(head: &str) -> String {
    format!("{VERSION_LINE}{head}\nvoid main() {{ gl_Position = vec4(0); }}\n")
}

pub(crate) fn fragment(head: &str) -> String {
    format!("{VERSION_LINE}{head}\nvoid main() {{}}\n")
}

/// Vertex data against the inputs of the vertex program.
#[test]
fn attributes_the_game_refuses() {
    use Component::{Float32, Sint16, Snorm8, Uint8, Unorm8};
    let Some(judge) = judge() else { return };
    let data: Data<'_> = &[
        ("A", Float32, 3),
        ("N", Snorm8, 4),
        ("C", Unorm8, 4),
        ("I", Sint16, 2),
        ("U", Uint8, 4),
        ("M", Float32, 4),
        ("M", Float32, 4),
    ];
    for (head, expected) in [
        ("layout(location = 3) in vec3 A;", "yes"),
        ("layout(location = 3) in float A;", "yes"),
        ("layout(location = 3) in vec4 C;", "yes"),
        ("layout(location = 3) in vec4 N;", "yes"),
        ("layout(location = 3) in ivec2 I;", "yes"),
        ("layout(location = 3) in uvec4 U;", "yes"),
        ("layout(location = 3) in vec3 Z;", "attribute Z: not in the vertex data"),
        ("layout(location = 3) in vec4 A;", "attribute A: 4 components, the data has 3"),
        (
            "layout(location = 3) in ivec3 A;",
            "attribute A: Int { bits: 32, signed: true } instead of Float { bits: 32 }",
        ),
        ("layout(location = 3) in ivec4 C;", "attribute C: Int"),
        ("layout(location = 3) in uvec2 I;", "attribute I: Int { bits: 32, signed: false } instead of Int"),
        ("layout(location = 3) in vec2 I;", "attribute I: Float"),
        ("layout(location = 3) in ivec4 U;", "attribute U: Int"),
        ("layout(location = 0, component = 0) in vec2 A;", "yes"),
        ("layout(location = 0, component = 1) in vec2 A;", "A: component chosen by the program"),
        // Of a matrix, the game only looks at the first column.
        ("layout(location = 3) in mat4 M;", "yes"),
        ("layout(location = 3) in mat3x4 A;", "attribute A: 4 components"),
        // The second `M` of the data goes to the location after the first one, whoever is there.
        ("layout(location = 0) in vec4 M; layout(location = 1) in vec4 D;", "yes"),
        ("layout(location = 0) in vec4 M; layout(location = 2) in vec4 D;", "attribute D: not in the vertex data"),
    ] {
        let programs = sources(&vertex(head), &fragment(""), &[]);
        assert_verdict(head, judge.pipeline(&pipeline(data, &[]), &programs), expected);
    }
    // The same name in a row from the end of one buffer to the start of the next: still a row.
    let mut two = pipeline(&[("M", Float32, 4)], &[]);
    two.vertex_buffers.push(two.vertex_buffers[0].clone());
    let head = "layout(location = 0) in vec4 M; layout(location = 1) in vec4 D;";
    assert_verdict("two buffers", judge.pipeline(&two, &sources(&vertex(head), &fragment(""), &[])), "yes");
}

/// Outputs of the vertex program against the inputs of the fragment program.
#[test]
fn varyings_the_game_refuses() {
    let Some(judge) = judge() else { return };
    let at_3 =
        |variable: &str| if variable.is_empty() { String::new() } else { format!("layout(location = 3) {variable}") };
    for (output, input, expected) in [
        ("out vec4 a;", "in vec4 b;", "yes"),
        ("out vec4 a;", "", "yes"),
        ("", "in vec4 b;", "input b of the fragment program: no output at location 3"),
        ("out vec4 a;", "in vec3 b;", "location 3: number of components of a and b differ"),
        ("out vec3 a;", "in vec4 b;", "location 3: number of components"),
        ("flat out int a;", "flat in int b;", "yes"),
        ("flat out int a;", "flat in uint b;", "location 3: type of a and b differ"),
        ("flat out vec4 a;", "in vec4 b;", "location 3: flat interpolation of a and b differ"),
        ("out vec4 a;", "flat in vec4 b;", "location 3: flat interpolation"),
        ("noperspective out vec4 a;", "in vec4 b;", "yes"),
        ("out vec4 a[2];", "in vec4 b[2];", "yes"),
        ("out vec4 a[3];", "in vec4 b[2];", "yes"),
        ("out vec4 a[2];", "in vec4 b;", "yes"),
        ("out vec4 a[2];", "in vec4 b[3];", "no output at location 5"),
        ("out vec4 a[2][2];", "in vec4 b[4];", "yes"),
        // A matrix takes one location for the game, which does not count its columns either.
        ("out mat4 a;", "in mat4 b;", "yes"),
        ("out mat3x4 a;", "in mat4 b;", "yes"),
        ("out mat4 a;", "in vec4 b;", "yes"),
        ("out mat4 a;", "in mat4x3 b;", "location 3: number of components"),
        ("out mat4 a;", "in vec4 b[2];", "no output at location 4"),
        ("out double a;", "", "a: Float { bits: 64 } between the two programs"),
        ("out Block { vec4 x; } a;", "", "Block: Struct between the two programs"),
    ] {
        let programs = sources(&vertex(&at_3(output)), &fragment(&at_3(input)), &[]);
        assert_verdict(&format!("{output} / {input}"), judge.pipeline(&pipeline(&[], &[]), &programs), expected);
    }
    let split = "layout(location = 0, component = 2) out vec2 a;";
    let programs = sources(&vertex(split), &fragment(""), &[]);
    assert_verdict(split, judge.pipeline(&pipeline(&[], &[]), &programs), "a: component chosen by the program");
}

/// Resources of the two programs, by name, used or not, against those of the pipeline.
#[test]
fn resources_the_game_refuses() {
    let Some(judge) = judge() else { return };
    let pipeline = pipeline(&[], &["BBlock", "TImage", "XTexels", "IPass"]);
    for (v, f, expected) in [
        ("uniform Block { vec4 a; };", "uniform Block { vec4 a; } b;", "yes"),
        ("", "uniform sampler2D Image;", "yes"),
        ("", "uniform samplerCube Image;", "yes"),
        ("", "uniform sampler2DArray Image;", "yes"),
        ("", "uniform usampler2D Image;", "yes"),
        ("uniform samplerBuffer Texels;", "", "yes"),
        ("", "uniform isamplerBuffer Texels;", "yes"),
        ("", "uniform Other { vec4 a; } Block;", "Other: unknown resource"),
        ("", "uniform sampler2D Unknown;", "Unknown: unknown resource"),
        ("", "uniform sampler2D Block;", "Block: Texture(1) instead of UniformBlock"),
        ("", "uniform Image { vec4 a; };", "Image: Block instead of Texture"),
        ("", "uniform samplerBuffer Image;", "Image: Texture(5) instead of Texture"),
        ("", "uniform sampler2D Texels;", "Texels: Texture(1) instead of TexelBuffer"),
        ("", "uniform sampler1D Image;", "Image: Texture(0) instead of Texture"),
        ("", "uniform sampler3D Image;", "Image: Texture(2) instead of Texture"),
        ("uniform sampler2D Image;", "uniform samplerCube Image;", "Image: not the same resource in the two programs"),
        ("", "buffer Block { vec4 a; };", "Block: Unsupported"),
        ("", "layout(rgba8) uniform image2D Image;", "Image: Unsupported"),
        ("", "uniform texture2D Image;", "Image: Unsupported"),
        ("", "uniform sampler Image;", "Image: Unsupported"),
        ("", "layout(push_constant) uniform Pushed { float a; };", "fragment program: pushed constants"),
        ("layout(push_constant) uniform Pushed { float a; };", "", "vertex program: pushed constants"),
        ("", "layout(input_attachment_index = 0) uniform subpassInput Pass;", "yes"),
        ("", "layout(input_attachment_index = 2) uniform subpassInput Pass;", "yes"),
        ("", "layout(input_attachment_index = 1) uniform subpassInput Pass;", "Pass: the pass gives no attachment 1"),
        ("", "layout(input_attachment_index = 3) uniform subpassInput Pass;", "Pass: the pass gives no attachment 3"),
        ("", "layout(input_attachment_index = 0) uniform subpassInput Anything;", "Anything: unknown resource"),
        (
            "",
            "layout(input_attachment_index = 0) uniform subpassInput Image;",
            "Image: Attachment(Some(0)) instead of Texture",
        ),
        ("", "uniform sampler2D Pass;", "Pass: Texture(1) instead of InputAttachment"),
    ] {
        let programs = sources(&vertex(v), &fragment(f), &[]);
        assert_verdict(&format!("{v} / {f}"), judge.pipeline(&pipeline, &programs), expected);
    }
}

/// Constants of the pipeline and of the game.
#[test]
fn constants_reach_the_programs() {
    let Some(judge) = judge() else { return };
    let expects = |name: &str| format!("#ifndef {name}\n#error no {name}\n#endif\n");
    let own =
        expects("RENDERPEARL_DEPTH_IS_ZERO_TO_ONE") + &expects("RENDERPEARL_INSTANCE_INDEX_INCLUDES_BASE_INSTANCE");
    let given = expects("FLAG") + "#if LEVEL != 3\n#error no level\n#endif\n";
    let programs = sources(&vertex(&own), &fragment(&given), &[]);
    let mut p = pipeline(&[], &[]);
    assert_verdict("none", judge.pipeline(&p, &programs), "no FLAG");
    p.defines.push(("FLAG".into(), None));
    assert_verdict("flag alone", judge.pipeline(&p, &programs), "no level");
    p.defines.push(("LEVEL".into(), Some("3".into())));
    assert_verdict("both", judge.pipeline(&p, &programs), "yes");
}

/// Includes are asked for while compiling: the conditions decide, and a missing file is a mistake of the program.
#[test]
fn includes_while_compiling() {
    let Some(judge) = judge() else { return };
    let includes = [
        ("minecraft:a.glsl", "#include <mine:deep/b.glsl>\nfloat a() { return b(); }\n"),
        ("mine:deep/b.glsl", "float b() { return 1.0; }\n"),
        ("minecraft:empty.glsl", ""),
        ("minecraft:loop.glsl", "#include <loop.glsl>\n"),
    ];
    let twice = "#include <twice.glsl>\n".repeat(2);
    let includes = [&includes[..], &[("minecraft:twice.glsl", &twice)]].concat();
    for (head, body, expected) in [
        ("#include <minecraft:a.glsl>", "a();", "yes"),
        ("#include <a.glsl>", "a();", "yes"),
        ("#include \"a.glsl\"", "a();", "yes"),
        ("#include <empty.glsl>\n#include <:a.glsl>", "a();", "yes"),
        ("#if 0\n#include <missing.glsl>\n#include <Not An Identifier>\n#endif", "", "yes"),
        ("#include <missing.glsl>", "", "not found"),
        ("#include <deep/b.glsl>", "", "not found"),
        ("#include <A.glsl>", "", "not an identifier"),
        ("#include <\u{e9}.glsl>", "", "not an identifier"),
        // The game never comes back from these.
        ("#include <loop.glsl>", "", "too many includes"),
        ("#include <twice.glsl>", "", "too many includes"),
    ] {
        let fragment = format!("{VERSION_LINE}{head}\nvoid main() {{ {body} }}\n");
        let programs = sources(&vertex(""), &fragment, &includes);
        assert_verdict(head, judge.pipeline(&pipeline(&[], &[]), &programs), expected);
    }
}

/// A launcher's folder whose list has one archive for this system. With it, the archive and a cache folder.
fn installation(test: &str, inside: &str, library: &[u8]) -> (Install, PathBuf, PathBuf) {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-{test}")));
    let archive = root.join("libraries").join("lwjgl").join("natives.jar");
    std::fs::create_dir_all(archive.parent().expect("parent")).expect("folder");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).expect("archive"));
    zip.start_file(inside, zip::write::SimpleFileOptions::default()).expect("entry");
    zip.write_all(library).expect("content");
    zip.finish().expect("archive");
    let bytes = std::fs::read(&archive).expect("archive");
    let sha1: String = Sha1::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let entry = |name: &str, system: &str, path: &str, sha1: &str| {
        format!(
            r#"{{"name": "org.lwjgl:{name}", "rules": [{{"action": "allow", "os": {{"name": "{system}"}}}}],
                "downloads": {{"artifact": {{"path": "{path}", "sha1": "{sha1}"}}}}}}"#
        )
    };
    let system = if OS == "macos" { "osx" } else { OS };
    let list = [
        entry("lwjgl:1", system, "lwjgl/other.jar", &sha1),
        entry("lwjgl-shaderc:1:natives-elsewhere", "elsewhere", "lwjgl/natives.jar", &sha1),
        entry("lwjgl-shaderc:1", system, "lwjgl/not-there.jar", &sha1),
        entry("lwjgl-shaderc:1:natives", system, "lwjgl/natives.jar", &sha1),
    ];
    let version_json = root.join("list.json");
    std::fs::write(&version_json, format!(r#"{{"libraries": [{}]}}"#, list.join(","))).expect("list");
    let (client_jar, cache) = (root.join("client.jar"), root.join("cache"));
    (Install { mc_dir: root, version: VERSION.into(), version_json, client_jar, java: None }, archive, cache)
}

/// The library comes out of an archive that has the fingerprint of the list, and a damaged copy is replaced. Anything
/// else is an error, never a guess, and what is no library does not load.
#[test]
fn only_the_library_of_the_game_is_taken() {
    let file = format!("{DLL_PREFIX}shaderc{DLL_SUFFIX}");
    let processor = if ARCH == "x86_64" { "x64" } else { "arm64" };
    let content = b"not really a library".repeat(100);
    let (install, archive, cache) =
        installation("library", &format!("{OS}/{processor}/org/lwjgl/shaderc/{file}"), &content);
    let path = library::extract(&install, &cache).expect("extracted");
    assert!(path.is_absolute());
    assert_eq!(std::fs::read(&path).expect("library"), content);
    let files =
        |dir: &Path| std::fs::read_dir(dir).expect("folder").map(|f| f.expect("file").file_name()).collect::<Vec<_>>();
    assert_eq!(files(&cache), [file.as_str()], "nothing left behind");

    let date = || std::fs::metadata(&path).and_then(|m| m.modified()).expect("date");
    let first = date();
    assert_eq!(library::extract(&install, &cache), Ok(path.clone()));
    assert_eq!(date(), first, "written once");
    let mut damaged = content.clone();
    damaged[50] ^= 1;
    std::fs::write(&path, damaged).expect("damage");
    library::extract(&install, &cache).expect("repaired");
    assert_eq!(std::fs::read(&path).expect("library"), content);
    assert!(Library::load(&path).is_err(), "not a library");

    let mut changed = std::fs::read(&archive).expect("archive");
    changed[60] ^= 1;
    std::fs::write(&archive, changed).expect("archive");
    let error = library::extract(&install, &cache).expect_err("changed archive");
    assert!(error.contains("natives.jar: fingerprint "), "{error}");
    std::fs::remove_file(&archive).expect("archive");
    assert!(library::extract(&install, &cache).is_err(), "no archive: the copy at hand is not trusted");

    let (other, _, cache) = installation("library-other", "elsewhere/x64/org/lwjgl/shaderc/shaderc.dll", &content);
    assert!(library::extract(&other, &cache).is_err(), "another processor");
    std::fs::write(&other.version_json, "{").expect("list");
    let error = library::extract(&other, &cache).expect_err("list unreadable");
    assert_eq!(error, format!("nothing for this system in the launcher's list of {VERSION}"));
}

/// SPIR-V written by hand: header, then instructions (number, words).
fn spirv(instructions: &[(u32, Vec<u32>)]) -> Vec<u8> {
    let mut words = vec![0x0723_0203, 0x0001_0500, 0, 1000, 0];
    for (op, operands) in instructions {
        words.push((operands.len() as u32 + 1) << 16 | op);
        words.extend(operands);
    }
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn text(s: &str) -> Vec<u32> {
    let mut bytes = s.as_bytes().to_vec();
    bytes.resize(s.len() / 4 * 4 + 4, 0);
    bytes.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect()
}

/// A module with everything the reader looks at. Types from 1, constants from 20, pointers from 30, variables from 50.
fn module() -> Vec<(u32, Vec<u32>)> {
    let name = |id: u32, s: &str| (5, [vec![id], text(s)].concat());
    let decorate = |words: &[u32]| (71, words.to_vec());
    let mut out = vec![
        (15, [vec![4, 99], text("main"), (50..=58).collect(), vec![60]].concat()),
        name(50, "array"),
        name(51, "matrix"),
        name(9, "Block"),
        name(52, "instance"),
        name(53, "image"),
        name(54, "texels"),
        name(57, "storage"),
        name(59, "not listed"),
        decorate(&[50, 30, 7]),
        decorate(&[50, 14]),
        decorate(&[51, 30, 2]),
        decorate(&[51, 31, 1]),
        decorate(&[9, 2]),
        (72, vec![10, 0, 11, 0]),
        decorate(&[56, 11, 42]),
    ];
    for id in [52, 53, 54, 57, 59] {
        out.extend([decorate(&[id, 34, 0]), decorate(&[id, 33, id])]);
    }
    out.extend([
        (19, vec![1]),
        (22, vec![2, 32]),
        (21, vec![3, 32, 1]),
        (23, vec![4, 3, 2]),
        (43, vec![3, 20, 3]),
        (50, vec![3, 21, 8]),
        (28, vec![5, 4, 20]),
        (28, vec![6, 5, 20]),
        (23, vec![7, 2, 3]),
        (24, vec![8, 7, 4]),
        (30, vec![9, 7]),
        (30, vec![10, 7]),
        (25, vec![11, 2, 1, 0, 0, 0, 1, 0]),
        (27, vec![12, 11]),
        (25, vec![13, 2, 5, 0, 0, 0, 1, 0]),
        (27, vec![14, 13]),
        (28, vec![15, 9, 21]),
        (32, vec![30, 1, 6]),
        (32, vec![31, 3, 8]),
        (32, vec![32, 2, 15]),
        (32, vec![33, 0, 12]),
        (32, vec![34, 0, 14]),
        (32, vec![35, 3, 10]),
        (32, vec![36, 1, 3]),
        (32, vec![37, 12, 9]),
        (32, vec![38, 9, 9]),
        (32, vec![39, 6, 2]),
        (59, vec![30, 50, 1]),
        (59, vec![31, 51, 3]),
        (59, vec![32, 52, 2]),
        (59, vec![33, 53, 0]),
        (59, vec![34, 54, 0]),
        (59, vec![35, 55, 3]),
        (59, vec![36, 56, 1]),
        (59, vec![37, 57, 12]),
        (59, vec![38, 58, 9]),
        (59, vec![33, 59, 0]),
        (59, vec![39, 60, 6]),
    ]);
    out
}

/// Names, types and lengths as the game reads them; built-in variables and those the entry point does not list are
/// left out.
#[test]
fn what_a_module_declares() {
    let resource = |name: &str, kind| Resource { name: name.into(), kind };
    let expected = Module {
        inputs: vec![Interface {
            name: "array".into(),
            location: 7,
            base: Base::Int { bits: 32, signed: true },
            components: 2,
            slots: 9,
            flat: true,
            component: 0,
        }],
        outputs: vec![Interface {
            name: "matrix".into(),
            location: 2,
            base: Base::Float { bits: 32 },
            components: 3,
            slots: 1,
            flat: false,
            component: 1,
        }],
        resources: vec![
            resource("Block", Kind::Block),
            resource("image", Kind::Texture(1)),
            resource("texels", Kind::Texture(5)),
            resource("Block", Kind::Unsupported),
        ],
        pushed: 1,
    };
    assert_eq!(reflect::read(&spirv(&module())), Ok(expected));

    let without = |op: u32, operands: &[u32]| {
        let mut module = module();
        let before = module.len();
        module.retain(|(o, w)| !(*o == op && w.starts_with(operands)));
        assert_eq!(module.len(), before - 1);
        reflect::read(&spirv(&module))
    };
    assert_eq!(without(71, &[50, 30]), Err("array: no location".into()));
    assert_eq!(without(71, &[53, 33]), Err("image: no binding".into()));
    assert_eq!(without(71, &[52, 34]), Err("Block: no binding".into()));
    assert_eq!(without(15, &[4]), Err("SPIR-V without an entry point".into()));
    assert_eq!(without(5, &[9]).expect("module").resources[0].name, "instance", "a block without a name of its own");
}

/// Whatever the bytes, an answer: random ones, then a module cut or changed anywhere.
#[test]
fn any_bytes_are_read_without_a_panic() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as u32
    };
    for len in 0..2000 {
        let bytes: Vec<u8> = (0..len).map(|_| random() as u8).collect();
        assert!(reflect::read(&bytes).is_err());
    }
    // Instructions the reader knows, with nonsense in them.
    let known = [5, 15, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 32, 43, 50, 59, 71, 72];
    for _ in 0..20_000 {
        let mut instructions = vec![(15, vec![0, 1, 0, 1, 2, 3, 4, 5, 6, 7])];
        for _ in 0..random() % 40 {
            let op = known[random() as usize % known.len()];
            let words = 0..random() % 9;
            let words = words.map(|_| if random() % 8 == 0 { random() } else { random() % 12 }).collect();
            instructions.push((op, words));
        }
        let _ = reflect::read(&spirv(&instructions));
    }
    let whole = spirv(&module());
    for cut in 0..whole.len() {
        let _ = reflect::read(&whole[..cut]);
    }
    for at in 0..whole.len() / 4 {
        for value in [0, 1, u32::MAX, random(), random() % 64, ((random() % 64) << 16) | 28] {
            let mut changed = whole.clone();
            changed[at * 4..at * 4 + 4].copy_from_slice(&value.to_le_bytes());
            let _ = reflect::read(&changed);
        }
    }
}
