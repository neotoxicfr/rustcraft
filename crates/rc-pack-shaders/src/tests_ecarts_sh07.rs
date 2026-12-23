//! What the game makes of a screen effect besides its programs: images, passes run, resources, files of the game alone.

use rc_data::shader_table::ResourceKind;

use crate::tests_ecarts_sh02::stack;
use crate::{Chain, FRAME, Program, Stage, game_sources};

/// An effect of passes `inputs > output`, inputs separated by commas; `d:` asks for the depth, `f:` for a file. `own`:
/// the images it declares, `!` in front of those that last from one frame to the next; any other belongs to the game.
fn chain(own: &[&str], passes: &[&str]) -> Chain {
    let target = |id: &&str| format!(r#""{}":{{"persistent":{}}}"#, id.trim_start_matches('!'), id.starts_with('!'));
    let targets: Vec<String> = own.iter().map(target).collect();
    let pass = |text: &&str| {
        let (inputs, output) = text.split_once('>').expect("inputs > output");
        let input = |(i, id): (usize, &str)| match (id.strip_prefix("f:"), id.strip_prefix("d:")) {
            (Some(file), _) => format!(r#"{{"sampler_name":"S{i}","location":"{file}","width":1,"height":1}}"#),
            (_, Some(id)) => format!(r#"{{"sampler_name":"S{i}","target":"{id}","use_depth_buffer":true}}"#),
            _ => format!(r#"{{"sampler_name":"S{i}","target":"{id}"}}"#),
        };
        let inputs: Vec<String> =
            inputs.split(',').map(str::trim).filter(|id| !id.is_empty()).enumerate().map(input).collect();
        let output = output.trim();
        format!(r#"{{"vertex_shader":"v","fragment_shader":"f","inputs":[{}],"output":"{output}"}}"#, inputs.join(","))
    };
    let passes: Vec<String> = passes.iter().map(pass).collect();
    let text = format!(r#"{{"targets":{{{}}},"passes":[{}]}}"#, targets.join(","), passes.join(","));
    Chain::parse(&text).unwrap_or_else(|| panic!("unreadable: {text}"))
}

/// A pass runs only if the frame, or an image kept for the next one, needs what it draws. Running them all would show
/// nothing more, but one the game never runs may be impossible to draw, and would lose the whole effect.
#[test]
fn the_game_drops_the_passes_nobody_reads() {
    /// Images of the effect, passes, passes run.
    type Case<'a> = (&'a str, &'a [&'a str], &'a [&'a str], &'a [usize]);
    let table: &[Case<'_>] = &[
        ("one after the other", &["a"], &["main > a", "a > main"], &[0, 1]),
        ("nobody reads it", &["a"], &["main > a", "main > main"], &[1]),
        ("nothing reaches the frame", &["a", "b"], &["main > a", "a > b"], &[]),
        ("kept for the next frame", &["!kept"], &["main > kept"], &[0]),
        ("what a kept image needs", &["a", "!kept"], &["main > a", "a > kept", "main > a"], &[0, 1]),
        // A pass keeps what the image it draws into held: the former one counts.
        ("drawn over", &["a"], &["main > a", "main > a", "a > main"], &[0, 1, 2]),
        ("read before it is drawn", &["a"], &["a > main", "main > a"], &[0]),
        ("depth too", &["a"], &["main > a", "d:a > main"], &[0, 1]),
        // An image of its own by that name hides the frame.
        ("frame hidden", &["main"], &["f:mine > main"], &[]),
        ("frame hidden and kept", &["!main"], &["f:mine > main"], &[0]),
        ("file", &[], &["f:mine > main"], &[0]),
        ("no pass", &["!kept"], &[], &[]),
    ];
    for (name, own, passes, run) in table {
        assert_eq!(chain(own, passes).passes_run().into_iter().collect::<Vec<_>>(), *run, "{name}");
    }
}

/// Images the game has to give, passes it drops included: the game looks at all of them.
#[test]
fn images_an_effect_does_not_declare() {
    let chain = chain(&["a"], &["main, a, f:file > a", "d:entity_outline > other:b", "a > main"]);
    let images: Vec<&str> = chain.images_of_the_game().into_iter().collect();
    assert_eq!(images, ["minecraft:entity_outline", FRAME, "other:b"]);
}

/// One resource per name: a block of the file takes the place of a block of the game, or of an image. The effect was
/// refused before its programs were compiled.
#[test]
fn a_block_of_the_file_takes_the_name() {
    let pass = |sampler: &str, block: &str| {
        let text = format!(
            r#"{{"passes":[{{"vertex_shader":"v","fragment_shader":"f","output":"main",
            "inputs":[{{"sampler_name":"{sampler}","target":"main"}}],
            "uniforms":{{"{block}":[{{"type":"int","value":1}}]}}}}]}}"#
        );
        Chain::parse(&text).expect("readable").passes.remove(0).pipeline("mine:e/0")
    };
    let (image, block) = (ResourceKind::Texture, ResourceKind::UniformBlock);
    let of_the_game = [("Globals", block), ("InSampler", image), ("SamplerInfo", block)];
    for (name, expected) in [
        ("Mine", [&of_the_game[..2], &[("Mine", block)], &of_the_game[2..]].concat()),
        ("Globals", of_the_game.to_vec()),
        ("SamplerInfo", of_the_game.to_vec()),
        ("InSampler", [&of_the_game[..1], &[("InSampler", block)], &of_the_game[2..]].concat()),
        ("In", [&of_the_game[..1], &[("In", block)], &of_the_game[1..]].concat()),
    ] {
        let pipeline = pass("In", name);
        let resources: Vec<_> = pipeline.resources.iter().map(|r| (r.name.as_str(), r.kind)).collect();
        assert_eq!(resources, expected, "{name}");
        assert!(pipeline.cull && pipeline.depth.is_none() && pipeline.vertex_buffers.is_empty());
    }
}

/// The files of the game under packs that replace and add some.
#[test]
fn the_files_of_the_game_alone() {
    let a = "assets/minecraft/shaders/core/a.vsh";
    let pack: &[(&str, &str)] = &[(a, "replaced"), ("assets/minecraft/shaders/core/new.vsh", "added")];
    let assets = stack("sh07", &[pack]);
    let (alone, game) = (game_sources(&assets), game_sources(&stack("sh07-alone", &[])));
    assert_eq!(alone, game);
    let program = Program { id: "minecraft:core/a".into(), stage: Stage::Vertex };
    assert!(alone.programs.get(&program).is_some_and(|text| text != "replaced"));
    assert!(!alone.includes.is_empty() && !alone.chains.is_empty());
}
