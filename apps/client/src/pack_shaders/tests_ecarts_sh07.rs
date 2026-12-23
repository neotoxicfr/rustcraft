//! Screen effects of the packs: bytes of their blocks, order of the list of a frame, images drawn on a real card from
//! packs of our own and from the game's files, and what follows an effect that fails.

use std::path::PathBuf;

use super::post_chain::{GameImages, Moments, PackEffects, Refusal};
use super::tests::{SmallGame, installed, over, witness_pack, write};
use super::uniforms::{self, FrameValues};
use super::*;
use crate::blur::Blur;
use crate::blur::tests::{TestFrame, difference, test_image};
use crate::commands::CommandUi;
use crate::debug_screen::post_line;
use crate::misc::Misc;
use crate::options::Options;
use crate::pack_stack::{PackStack, VANILLA};
use crate::post_fx::{Effect, PostFx};
use crate::reload::{PackFailure, Packs};
use crate::render::upload::Uploader;
use crate::resources::Dropped;

pub(super) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
/// A folder of a pack: paths and texts.
pub(super) type Files<'a> = &'a [(&'a str, &'a str)];

fn sources(replaced: Replaced, unjudged: Option<Unjudged>) -> PackShaderSources {
    PackShaderSources { replaced, unjudged, left_out: BTreeSet::new() }
}

pub(super) fn effects_of(assets: Assets) -> PackEffects {
    let replaced = rc_pack_shaders::scan(&assets).expect("something replaced");
    PackEffects::new(Arc::new(sources(replaced, None)), Arc::new(assets)).expect("effects")
}

/// Values of the file one after the other, each at the next multiple of its alignment; a matrix is written column
/// after column, the file gives it row after row.
#[test]
fn blocks_are_laid_out_like_the_game_does() {
    use rc_pack_shaders::Uniform::{Float, IVec3, Int, Mat4, Vec2, Vec3, Vec4};
    let words = |bytes: Vec<u8>| -> Vec<f32> {
        bytes.as_chunks::<4>().0.iter().map(|word| f32::from_le_bytes(*word)).collect()
    };
    let int = |i: i32| f32::from_le_bytes(i.to_le_bytes());
    for (name, values, expected) in [
        ("nothing", vec![], vec![]),
        ("numbers", vec![Float(1.0), Int(7), Float(2.0)], vec![1.0, int(7), 2.0]),
        ("pair after a number", vec![Float(1.0), Vec2([2.0, 3.0])], vec![1.0, 0.0, 2.0, 3.0]),
        (
            "number in the hole left by three",
            vec![Vec3([1.0, 2.0, 3.0]), Float(4.0), IVec3([5, 6, 7])],
            vec![1.0, 2.0, 3.0, 4.0, int(5), int(6), int(7)],
        ),
        ("four after a number", vec![Int(1), Vec4([2.0; 4])], vec![int(1), 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0]),
        (
            "matrix",
            vec![Mat4(std::array::from_fn(|i| i as f32))],
            [[0.0, 4.0, 8.0, 12.0], [1.0, 5.0, 9.0, 13.0], [2.0, 6.0, 10.0, 14.0], [3.0, 7.0, 11.0, 15.0]].concat(),
        ),
    ] {
        assert_eq!(words(uniforms::block(&values)), expected, "{name}");
    }
    assert_eq!(words(uniforms::sizes([(853, 479), (16, 8)])), [853.0, 479.0, 16.0, 8.0]);

    let values = FrameValues {
        camera: [-0.25, 64.5, 10.0],
        glint_strength: 0.75,
        game_time: 24_000 * 5 + 6_000,
        partial_tick: 0.5,
        size: (640, 360),
        menu_blur: 5,
        rgss: true,
        lights: [[0.25, 0.5, 0.75], [1.0, 2.0, 3.0]],
        fog: None,
    };
    let bits = |words: Vec<f32>| words.into_iter().map(f32::to_bits).collect::<Vec<_>>();
    let expected =
        [[int(-1), int(64), int(10), 0.75], [-0.75, -0.5, 0.0, 6000.5 / 24000.0], [640.0, 360.0, int(5), int(1)]];
    let block = |name: &str| bits(words(values.block(name).unwrap_or_else(|| panic!("no block {name}"))));
    assert_eq!(block("Globals"), bits(expected.concat()));
    assert_eq!(block("Lighting"), bits(vec![0.25, 0.5, 0.75, 0.0, 1.0, 2.0, 3.0]));
    assert_eq!(block("Fog"), bits([vec![0.0; 4], vec![f32::MAX; 6]].concat()));
    let projection = words(values.block("Projection").expect("matrix"));
    let on_screen = |at: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|row| (0..3).map(|i| projection[4 * i + row] * at[i]).sum::<f32>() + projection[12 + row])
    };
    for (at, expected) in [([0.0, 0.0, -0.1], [-1.0, -1.0, 1.0]), ([640.0, 90.0, -1000.0], [1.0, -0.5, 0.0])] {
        let found = on_screen(at);
        assert!(found.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{at:?}: {found:?}");
    }
    assert_eq!(values.block("Mine"), None);
}

/// The effect the packs may add to every frame, those of the server in their order, then the one of the entity watched:
/// each from the packs if they have something to say about it, even hidden. It was ours or nothing.
#[test]
fn the_list_of_a_frame_with_packs() {
    let g = SmallGame::new("sh07-list");
    let empty = r#"{"passes":[]}"#;
    let pack = g.pack(
        "effects",
        &[
            ("assets/minecraft/post_effect/end_of_frame.json", empty),
            ("assets/minecraft/post_effect/creeper.json", empty),
            ("assets/mine/post_effect/a/own.json", empty),
        ],
    );
    let packs = effects_of(g.assets(&[pack]));
    let number = |id: &str| Effect::Pack(packs.number(id).expect("effect of the pack"));
    let server = ["minecraft:spider", "mine:a/own", "mine:unknown", "invert"].map(str::to_owned).to_vec();
    let mut misc = Misc::default();
    misc.server_effects = server;
    let mut list = Vec::new();
    misc.effects(Some(3), Some("creeper"), false, Some(&packs), &mut list);
    let every_frame = number("minecraft:end_of_frame");
    let expected = [every_frame, Effect::Spider, number("mine:a/own"), Effect::Invert, number("creeper")];
    assert_eq!(list, expected);
    let line = "Post: minecraft:end_of_frame, minecraft:spider, mine:a/own, minecraft:invert, minecraft:creeper";
    assert_eq!(post_line(&list, Some(&packs)).as_deref(), Some(line));
    misc.effects(Some(3), Some("creeper"), false, None, &mut list);
    assert_eq!(list, [Effect::Spider, Effect::Invert, Effect::Creeper], "without a pack");
}

/// Packs that only change programs of the world, or whose shaders could not be judged: nothing is made for the effects.
#[test]
fn nothing_exists_without_an_effect() {
    let g = SmallGame::new("sh07-none");
    let effect = [("assets/mine/post_effect/own.json", r#"{"passes":[]}"#)];
    let cases = [("world", super::tests::GOOD_SHADER, None), ("not judged", &effect[..], Some(Unjudged::NoCompiler))];
    for (name, files, unjudged) in cases {
        let assets = g.assets(&[g.pack(name, files)]);
        let replaced = rc_pack_shaders::scan(&assets).expect("something replaced");
        let shaders = Arc::new(sources(replaced, unjudged));
        assert!(PackEffects::new(shaders, Arc::new(assets)).is_none(), "{name}");
    }
}

/// `/posteffect` offers the effects of the packs too, and no longer those they hide.
#[test]
fn effects_offered_with_packs() {
    let g = SmallGame::new("sh07-offered");
    let pack = g.pack("effects", &[("assets/mine/post_effect/own.json", r#"{"passes":[]}"#)]);
    let replaced = rc_pack_shaders::scan(&g.assets(&[pack])).expect("something replaced");
    let mut ui = CommandUi::with_data(&Arc::new(rc_data::VersionData::default()));
    let game = ui.data.post_effects.clone();
    ui.set_post_effects(Some(&sources(replaced.clone(), None)));
    assert_eq!(ui.data.post_effects, ["mine:own"], "the small game has none");
    ui.set_post_effects(Some(&sources(replaced, Some(Unjudged::NoCompiler))));
    assert_eq!(ui.data.post_effects, game, "none of the packs is drawn");
    ui.set_post_effects(None);
    assert_eq!(ui.data.post_effects, game);
}

/// A card, and everything that draws the effects of a frame.
struct Rig {
    device: wgpu::Device,
    queue: wgpu::Queue,
    up: Uploader,
    ours: PostFx,
    blur: Blur,
}

pub(super) const VALUES: FrameValues = FrameValues {
    camera: [0.0; 3],
    glint_strength: 0.75,
    game_time: 0,
    partial_tick: 0.0,
    size: (0, 0),
    menu_blur: 5,
    rgss: false,
    lights: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    fog: None,
};

impl Rig {
    fn new() -> Option<Rig> {
        let (device, queue) = crate::render::upload::tests::gpu()?;
        let (ours, blur) = (PostFx::new(&device, FORMAT), Blur::new(&device, FORMAT));
        Some(Rig { up: Uploader::new(&device, true), ours, blur, device, queue })
    }

    /// One frame: `image`, then the effects `ids`. Gives the effects applied, and the image.
    fn draw(
        &mut self,
        mut packs: Option<&mut PackEffects>,
        size: (u32, u32),
        image: &[u8],
        ids: &[&str],
    ) -> (Vec<Effect>, Vec<u8>) {
        let frame = TestFrame::new(&self.device, size, FORMAT);
        frame.fill(&self.queue, image);
        let mut list: Vec<Effect> = ids.iter().filter_map(|id| Effect::with_packs(id, packs.as_deref())).collect();
        let values = FrameValues { size, ..VALUES };
        let (device, queue, up, blur) = (&self.device, &self.queue, &mut self.up, &mut self.blur);
        if let Some(packs) = &mut packs {
            packs.prepare(device, queue, up, FORMAT, &values, &mut list, Moments::default());
        }
        let mut enc = device.create_command_encoder(&Default::default());
        let packs = packs.map(|packs| (packs, &values, GameImages::default()));
        let (texture, view) = (&frame.texture, &frame.view);
        self.ours.run(device, queue, up, &mut enc, texture, view, &list, blur, VALUES.menu_blur, packs, None);
        self.up.submit(queue, enc.finish());
        (list, frame.read(&self.device, &self.queue))
    }
}

/// The game's own effects, drawn from its files by the path of the packs, and by ours: the same images, but for the
/// rounding of a byte. With a frame of odd sides too: the blocks of the creeper start from the bottom. The creeper
/// always, and the spider at 320 × 240, read right between two rows: 11 % of the bytes changed when our images started
/// from the top.
#[test]
fn the_effects_of_the_game_draw_like_ours() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let mut packs = effects_of(over(&install, &witness_pack(&install, "sh07")));
    for (n, size) in [(320, 240), (853, 479), (320, 240)].into_iter().enumerate() {
        for id in ["invert", "creeper", "spider", "blur"] {
            let image = test_image(size, 0x2545_f491 + n as u64);
            let (list, ours) = rig.draw(None, size, &image, &[id]);
            assert_eq!(list, [Effect::from_id(id).expect("one of ours")]);
            let (list, theirs) = rig.draw(Some(&mut packs), size, &image, &[id]);
            assert_eq!(list, [Effect::Pack(packs.number(id).expect("replaced"))]);
            let (differing, largest) = difference(&theirs, &ours);
            let share = 100.0 * differing as f64 / ours.len() as f64;
            eprintln!("{id}, {size:?}: {share:.3} % of the bytes differ, by {largest} at most");
            assert!(largest <= 1 && share < 1.0, "{id}, {size:?}: {largest} levels, {share:.3} % of the bytes");
            assert!(difference(&ours, &image).0 > 0, "{id} draws something");
        }
    }
}

const VERTEX: &str = "#version 450
layout(location = 0) out vec2 at;
void main() {
    gl_Position = vec4(gl_VertexIndex == 1 ? 3.0 : -1.0, gl_VertexIndex == 2 ? 3.0 : -1.0, 0.0, 1.0);
    at = gl_Position.xy * 0.5 + 0.5;
}
";

/// A fragment program with these declarations and this colour, `at`: coordinates from the bottom left corner.
pub(super) fn fragment(declarations: &str, colour: &str) -> String {
    format!(
        "#version 450
layout(location = 0) in vec2 at;
layout(location = 0) out vec4 colour;
{declarations}
void main() {{ colour = {colour}; }}
"
    )
}

/// A pass of `mine:v` and `mine:<fragment>`. Inputs `A=mine:x`: image, `A~mine:x`: its depth, `A:mine:x`: file.
pub(super) fn pass(fragment: &str, inputs: &[&str], output: &str, uniforms: &str) -> String {
    let input = |text: &&str| {
        let (name, source) = text.split_at(1);
        let id = &source[1..];
        match source.as_bytes()[0] {
            b':' => format!(r#"{{"sampler_name":"{name}","location":"{id}","width":3,"height":3}}"#),
            b'~' => format!(r#"{{"sampler_name":"{name}","target":"{id}","use_depth_buffer":true}}"#),
            _ => format!(r#"{{"sampler_name":"{name}","target":"{id}"}}"#),
        }
    };
    let inputs: Vec<String> = inputs.iter().map(input).collect();
    format!(
        r#"{{"vertex_shader":"mine:v","fragment_shader":"{fragment}","output":"{output}","inputs":[{}],"uniforms":{{{uniforms}}}}}"#,
        inputs.join(",")
    )
}

pub(super) fn effect(targets: &str, passes: &[String]) -> String {
    format!(r#"{{"targets":{{{targets}}},"passes":[{}]}}"#, passes.join(","))
}

/// A pack folder of this name with `mine:v` and `files`.
pub(super) fn pack(test: &str, files: Files<'_>) -> PathBuf {
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-effects-{test}")));
    write(&pack, &[("assets/mine/shaders/v.vsh", VERTEX)]);
    write(&pack, files);
    pack
}

/// Texel (x, y) of a frame, from its top left corner: red, green, blue, alpha.
pub(super) fn texel(image: &[u8], size: (u32, u32), (x, y): (u32, u32)) -> [u8; 4] {
    let at = ((y * size.0 + x) * 4) as usize;
    let [b, g, r, a] = image[at..at + 4].try_into().expect("a texel");
    [r, g, b, a]
}

/// An image kept from one frame to the next goes on from what it held, unless the effect was not asked for in between
/// or its size changed: one of the size of the screen starts again, one of its own size does not.
#[test]
fn a_kept_image_goes_on_from_frame_to_frame() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let step = r#""Step":[{"type":"float","value":0.0392156863}]"#;
    let plus = |image: &str| pass("mine:plus", &[&format!("A={image}")], image, step);
    let targets = r#""mine:screen":{"persistent":true,"clear_color":[0,0,0,1]},
        "mine:fixed":{"persistent":true,"width":4,"height":4,"clear_color":[0,0,0,1]},
        "mine:short":{"clear_color":[0,0,0,1]}"#;
    let show = pass("mine:show", &["A=mine:screen", "B=mine:fixed", "C=mine:short"], "minecraft:main", "");
    let trail = effect(targets, &[plus("mine:screen"), plus("mine:fixed"), plus("mine:short"), show]);
    let plus = fragment(
        "uniform sampler2D ASampler; layout(std140) uniform Step { float amount; };",
        "texture(ASampler, at) + vec4(amount, 0.0, 0.0, 0.0)",
    );
    let show = fragment(
        "uniform sampler2D ASampler, BSampler, CSampler;",
        "vec4(texture(ASampler, at).r, texture(BSampler, at).r, texture(CSampler, at).r, 1.0)",
    );
    let files = [
        ("assets/mine/post_effect/trail.json", trail.as_str()),
        ("assets/mine/shaders/plus.fsh", &plus),
        ("assets/mine/shaders/show.fsh", &show),
    ];
    let mut packs = effects_of(over(&install, &pack("trail", &files)));
    let number = packs.number("mine:trail").expect("effect of the pack");
    let (small, large) = ((32, 24), (48, 40));
    for (n, (size, asked, expected)) in [
        (small, true, [10, 10, 10]),
        (small, true, [20, 20, 10]),
        (small, true, [30, 30, 10]),
        (large, true, [10, 40, 10]),
        (large, true, [20, 50, 10]),
        (large, false, [0, 0, 0]),
        (large, true, [10, 10, 10]),
    ]
    .into_iter()
    .enumerate()
    {
        let image = [0, 0, 0, 255].repeat((size.0 * size.1) as usize);
        let ids: &[&str] = if asked { &["mine:trail"] } else { &[] };
        let (_, drawn) = rig.draw(Some(&mut packs), size, &image, ids);
        let [r, g, b, _] = texel(&drawn, size, (5, 5));
        assert_eq!([r, g, b], expected, "frame {n}");
        assert_eq!(packs.images(number), if asked { 4 } else { 0 }, "frame {n}: images on the card");
    }
}

/// The first row of an image is the bottom of the screen, and the first row of a file is read there. A pass is given
/// the real sizes of its images, whatever the file says; a file that does not exist is the missing texture.
#[test]
fn images_files_and_sizes_as_the_game_gives_them() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let size = (64, 48);
    let corner = effect("", &[pass("mine:corner", &["A:mine:rows"], "minecraft:main", "")]);
    let corner_program = fragment(
        "uniform sampler2D ASampler;",
        "gl_FragCoord.y < 1.0 ? vec4(gl_FragCoord.x < 1.0 ? 1.0 : 0.0, 1.0, 1.0, 1.0) : texture(ASampler, at)",
    );
    let inputs = ["A=minecraft:main", "B=mine:small", "C:mine:none", "D~mine:small"];
    let sizes = effect(r#""mine:small":{"width":7,"height":5}"#, &[pass("mine:sizes", &inputs, "minecraft:main", "")]);
    let sizes_program = fragment(
        "uniform sampler2D ASampler, CSampler, DSampler;
layout(std140) uniform SamplerInfo { vec2 target; vec2 a; vec2 b; vec2 c; vec2 d; };",
        "at.x < 0.5 ? vec4(target.x, a.y, b.x, b.y) / 255.0
        : at.y < 0.5 ? vec4(c.x, d.x, textureSize(DSampler, 0).y, 255.0) / 255.0 + texture(DSampler, at).r
        : texture(CSampler, vec2(0.75, 0.25)) + texture(ASampler, at) * 0.0",
    );
    let pack = pack(
        "corner",
        &[
            ("assets/mine/post_effect/corner.json", &corner),
            ("assets/mine/shaders/corner.fsh", &corner_program),
            ("assets/mine/post_effect/sizes.json", &sizes),
            ("assets/mine/shaders/sizes.fsh", &sizes_program),
        ],
    );
    // Two rows of one texel: red, then blue.
    let mut rows = Vec::new();
    let mut encoder = png::Encoder::new(&mut rows, 1, 2);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().expect("header");
    writer.write_image_data(&[200, 0, 0, 255, 0, 0, 200, 255]).expect("rows");
    writer.finish().expect("end");
    let folder = pack.join("assets/mine/textures/effect");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("rows.png"), rows).expect("write");

    let mut packs = effects_of(over(&install, &pack));
    let image = test_image(size, 7);
    let (_, corner) = rig.draw(Some(&mut packs), size, &image, &["mine:corner"]);
    let at = |x, y| texel(&corner, size, (x, y));
    assert_eq!((at(0, 47), at(1, 47)), ([255; 4], [0, 255, 255, 255]), "bottom row of the screen");
    assert_eq!((at(0, 46), at(63, 25)), ([200, 0, 0, 255], [200, 0, 0, 255]), "first row of the file");
    assert_eq!((at(0, 0), at(63, 22)), ([0, 0, 200, 255], [0, 0, 200, 255]), "last row of the file");

    let (_, sizes) = rig.draw(Some(&mut packs), size, &image, &["mine:sizes"]);
    let at = |x, y| texel(&sizes, size, (x, y));
    assert_eq!(at(3, 20), [64, 48, 7, 5], "output, frame, image of the effect");
    assert_eq!(at(60, 40), [16, 7, 5, 255], "missing texture, empty depth");
    assert_eq!(at(60, 3), [248, 0, 248, 255], "missing texture");
}

/// A pass that declares a block the game knows is given the values of the file, or those of the game if the list is
/// empty. Such an effect was not drawn at all.
#[test]
fn blocks_of_the_game_declared_by_the_file() {
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let size = (64, 48);
    let program = fragment(
        "layout(std140) uniform Globals { ivec3 block; float glint; vec3 offset; float day; vec2 screen; int blur; int rgss; };
layout(std140) uniform SamplerInfo { vec2 target; };
layout(std140) uniform Projection { mat4 projection; };
layout(std140) uniform Fog { vec4 fog; float start; };
layout(std140) uniform Lighting { vec3 light0; vec3 light1; };",
        "at.x < 0.5 ? vec4(glint, screen.x / 255.0, target.x / 255.0, target.y / 255.0)
        : vec4(projection[0][0] * 8.0, start > 1e38 ? 1.0 : start, light0.x, light1.y)",
    );
    let empty = r#""Globals":[],"SamplerInfo":[],"Projection":[],"Fog":[],"Lighting":[]"#;
    let zeros = r#"{"type":"vec3","value":[0,0,0]}"#;
    let filled = format!(
        r#""Globals":[{{"type":"ivec3","value":[0,0,0]}},{{"type":"float","value":0.2}},{zeros},
            {{"type":"float","value":0}},{{"type":"vec2","value":[51,0]}}],
        "SamplerInfo":[{{"type":"vec2","value":[102,153]}}],
        "Projection":[{{"type":"float","value":0.025}}],
        "Fog":[{{"type":"vec4","value":[0,0,0,0]}},{{"type":"float","value":0.4}}],
        "Lighting":[{{"type":"vec3","value":[0.6,0,0]}},{{"type":"vec3","value":[0,0.8,0]}}]"#
    );
    let effects = [empty, &filled].map(|blocks| effect("", &[pass("mine:blocks", &[], "minecraft:main", blocks)]));
    let files = [
        ("assets/mine/shaders/blocks.fsh", program.as_str()),
        ("assets/mine/post_effect/empty.json", &effects[0]),
        ("assets/mine/post_effect/filled.json", &effects[1]),
    ];
    let mut packs = effects_of(over(&install, &pack("blocks", &files)));
    let image = test_image(size, 11);
    for (id, left, right) in [
        ("mine:empty", [191, 64, 64, 48], [64, 255, 255, 255]),
        ("mine:filled", [51, 51, 102, 153], [51, 102, 153, 204]),
    ] {
        let (_, drawn) = rig.draw(Some(&mut packs), size, &image, &[id]);
        assert_eq!((texel(&drawn, size, (3, 20)), texel(&drawn, size, (60, 20))), (left, right), "{id}");
    }
}

/// What becomes of an effect that cannot be drawn: ignored until the resources are loaded again, the packs given up
/// (once), the game's own programs in place of a faulty one, or our own drawing.
#[test]
fn what_follows_an_effect_that_fails() {
    use Refusal::{Compile, Ignored, NotOurs};
    let (Some(install), Some(mut rig)) = (installed(), Rig::new()) else { return };
    let red = fragment("", "vec4(1.0, 0.0, 0.0, 1.0)");
    let reads = fragment("layout(std140) uniform Step { float amount; };", "vec4(amount)");
    let depth = fragment("uniform sampler2D ASampler;", "texture(ASampler, at)");
    let level = fragment("uniform sampler2D ASampler;", "vec4(textureQueryLod(ASampler, at), 0.0, 1.0)");
    let main = "minecraft:main";
    let red_pass = || pass("mine:red", &[], main, "");
    let one = |pass: String| effect("", &[pass]);
    let block = fragment("layout(std140) uniform ASampler { float amount; };", "vec4(amount)");
    let same_name = r#""ASampler":[{"type":"float","value":1.0}]"#;
    let mistake = "mistake";
    let hidden = r#"{"pack":{"description":"t"},"filter":{"block":[{"path":"post_effect/invert.json"}]}}"#;
    let wide = r#""mine:wide":{"width":1000000}"#;

    /// Effect asked for, file of the pack, its text.
    type Case<'a> = (&'a str, &'a str, String, Option<Refusal>, Option<Effect>);
    let own = Some(Effect::Pack(0));
    let (invert, invert_file) = ("minecraft:invert", "assets/minecraft/post_effect/invert.json");
    let (mine, mine_file) = ("mine:own", "assets/mine/post_effect/own.json");
    let cases: [(&str, Case<'_>); 19] = [
        ("drawn", (mine, mine_file, one(red_pass()), None, own)),
        ("hidden by the pack", (invert, "pack.mcmeta", hidden.into(), Some(Ignored), None)),
        ("unreadable", (invert, invert_file, "{".into(), Some(Ignored), None)),
        (
            "image of the outlines",
            (mine, mine_file, one(pass("mine:red", &["A=entity_outline"], main, "")), Some(Ignored), None),
        ),
        (
            "image named like a block, read as an image",
            (mine, mine_file, one(pass("mine:depth", &["A=minecraft:main"], main, same_name)), Some(Compile), None),
        ),
        (
            "image named like a block, read as a block",
            (mine, mine_file, one(pass("mine:block", &["A=minecraft:main"], main, same_name)), Some(Ignored), None),
        ),
        (
            "image named like a block, not read",
            (mine, mine_file, one(pass("mine:red", &["A=minecraft:main"], main, same_name)), None, own),
        ),
        ("no such program", (mine, mine_file, one(pass("mine:none", &[], main, "")), Some(Compile), None)),
        ("faulty program", (mine, mine_file, one(pass("mine:faulty", &[], main, "")), Some(Compile), None)),
        (
            "faulty program of a pass that never runs",
            (
                mine,
                mine_file,
                effect(r#""mine:a":{}"#, &[pass("mine:faulty", &[], "mine:a", ""), red_pass()]),
                Some(Compile),
                None,
            ),
        ),
        // The game's own program comes back.
        ("faulty program of the game", (invert, "assets/minecraft/shaders/post/invert.fsh", mistake.into(), None, own)),
        (
            "block without a value",
            (mine, mine_file, one(pass("mine:reads", &[], main, r#""Step":[]"#)), Some(Ignored), None),
        ),
        (
            "block without a value in a pass that never runs",
            (
                mine,
                mine_file,
                effect(r#""mine:a":{}"#, &[pass("mine:reads", &[], "mine:a", r#""Step":[]"#), red_pass()]),
                None,
                own,
            ),
        ),
        (
            "image too wide",
            (
                mine,
                mine_file,
                effect(wide, &[pass("mine:red", &[], "mine:wide", ""), pass("mine:red", &["A=mine:wide"], main, "")]),
                Some(Ignored),
                None,
            ),
        ),
        ("image too wide never used", (mine, mine_file, effect(wide, &[red_pass()]), None, own)),
        ("depth of the frame", (mine, mine_file, one(pass("mine:depth", &["A~minecraft:main"], main, "")), None, own)),
        (
            "not translated",
            (mine, mine_file, one(pass("mine:level", &["A=minecraft:main"], main, "")), Some(NotOurs), None),
        ),
        (
            "not translated, an effect we have",
            (
                invert,
                invert_file,
                one(pass("mine:level", &["A=minecraft:main"], main, "")),
                Some(NotOurs),
                Some(Effect::Invert),
            ),
        ),
        ("no pass at all", (mine, mine_file, effect("", &[]), None, own)),
    ];
    let size = (16, 16);
    let image = test_image(size, 3);
    for (n, (name, (id, path, text, refusal, applied))) in cases.into_iter().enumerate() {
        let common = [
            ("assets/mine/shaders/red.fsh", red.as_str()),
            ("assets/mine/shaders/reads.fsh", &reads),
            ("assets/mine/shaders/block.fsh", &block),
            ("assets/mine/shaders/depth.fsh", &depth),
            ("assets/mine/shaders/level.fsh", &level),
            ("assets/mine/shaders/faulty.fsh", mistake),
            // Fails too, to see that the packs are given up once.
            (
                "assets/zzz/post_effect/last.json",
                r#"{"passes":[{"vertex_shader":"no","fragment_shader":"no","output":"main"}]}"#,
            ),
        ];
        let folder = pack(&format!("fails-{n}"), &common);
        write(&folder, &[(path, &text)]);
        let mut packs = effects_of(over(&install, &folder));
        assert!(packs.take_failure().is_none());
        for again in [false, true] {
            let (list, drawn) = rig.draw(Some(&mut packs), size, &image, &[id]);
            assert_eq!(list, Vec::from_iter(applied), "{name}");
            assert_eq!(packs.refusal(packs.number(id).expect("decided by the pack")), refusal, "{name}");
            let given_up = packs.take_failure();
            assert_eq!(given_up.is_some(), refusal == Some(Compile) && !again, "{name}: {given_up:?}");
            let changed = difference(&drawn, &image).0 > 0;
            assert_eq!(changed, applied.is_some() && name != "no pass at all", "{name}");
        }
        let (list, _) = rig.draw(Some(&mut packs), size, &image, &["zzz:last"]);
        assert_eq!(
            (list.len(), packs.take_failure().is_some()),
            (0, refusal != Some(Compile)),
            "{name}: given up once"
        );
    }
}

/// Effects the player is told are not drawn the way of the pack: those the game draws and we do not. An effect the game
/// ignores or gives up the packs for is none of them.
#[test]
fn the_effects_left_out_are_told() {
    let Some(install) = installed() else { return };
    let red = fragment("", "vec4(1.0, 0.0, 0.0, 1.0)");
    let depth = fragment("uniform sampler2D ASampler;", "texture(ASampler, at)");
    let level = fragment("uniform sampler2D ASampler;", "vec4(textureQueryLod(ASampler, at), 0.0, 1.0)");
    let main = "minecraft:main";
    let of_the_frame = ["A~minecraft:main"];
    let red_pass = || pass("mine:red", &[], main, "");
    let cases = [
        ("drawn", effect("", &[red_pass()]), false),
        ("no pass", effect("", &[]), false),
        ("depth", effect("", &[pass("mine:depth", &of_the_frame, main, "")]), false),
        (
            "depth in a pass that never runs",
            effect(r#""mine:a":{}"#, &[pass("mine:depth", &of_the_frame, "mine:a", ""), red_pass()]),
            false,
        ),
        ("not translated", effect("", &[pass("mine:level", &["A=minecraft:main"], main, "")]), true),
        ("faulty", effect("", &[pass("mine:faulty", &[], main, "")]), false),
        ("image of the outlines", effect("", &[pass("mine:red", &["A=entity_outline"], main, "")]), false),
    ];
    for (n, (name, text, left_out)) in cases.into_iter().enumerate() {
        let files = [
            ("assets/mine/shaders/red.fsh", red.as_str()),
            ("assets/mine/shaders/depth.fsh", &depth),
            ("assets/mine/shaders/level.fsh", &level),
            ("assets/mine/shaders/faulty.fsh", "mistake"),
            ("assets/mine/post_effect/own.json", &text),
        ];
        let folder = pack(&format!("told-{n}"), &files);
        let replaced = rc_pack_shaders::scan(&over(&install, &folder)).expect("an effect");
        let expected = BTreeSet::from_iter(left_out.then(|| "mine:own".to_owned()));
        assert_eq!(post_chain::left_out(&replaced), expected, "{name}");
        let told = left_out.then_some(warning::Case::PartlyIgnored);
        assert_eq!(warning::case_of_pack(&folder), told, "{name}");
    }
}

/// An effect that does not compile in game: the packs of the player go and the resources are loaded again, with a second
/// line in the notification; if only the packs of a server are left, the session is given up. Nothing happened before.
#[test]
fn packs_given_up_in_game() {
    let failed = |selected: &[&str], server: bool| {
        let stack = PackStack {
            selected: selected.iter().map(|id| (*id).to_owned()).collect(),
            server: server.then(|| PathBuf::from("server.zip")).into_iter().collect(),
            ..Default::default()
        };
        (Packs::new(stack, false), Options::default())
    };
    for (selected, server) in [(&[VANILLA, "file/a"][..], false), (&[VANILLA, "file/a", "file/b"], true)] {
        let (mut packs, mut options) = failed(selected, server);
        assert!(packs.give_up(&mut options), "loaded again");
        assert_eq!((packs.stack.selected.as_slice(), packs.failure), (&[VANILLA.to_owned()][..], None));
        assert_eq!(packs.stack.server.len(), usize::from(server), "the packs of the server stay");
        assert!(options.list("resourcePacks").is_empty());
        packs.applied(Dropped::Nothing);
        assert_eq!(packs.failure.take(), Some(PackFailure::InGame));
        packs.applied(Dropped::Nothing);
        assert_eq!(packs.failure, None, "said once");
        // The same effect fails again with the packs of the server alone.
        assert!(!packs.give_up(&mut options), "session given up");
        assert_eq!(packs.failure, Some(PackFailure::Loading));
        assert_eq!(packs.stack.server.len(), usize::from(server));
    }
    // The recovery itself fails: the message of a failed load.
    let (mut packs, mut options) = failed(&[VANILLA, "file/a"], true);
    assert!(packs.give_up(&mut options));
    packs.applied(Dropped::All);
    assert_eq!(packs.failure, Some(PackFailure::Loading));
    assert!(PackFailure::Loading.message().is_none());
    let message = format!("{:?}", PackFailure::InGame.message().expect("second line"));
    assert!(message.contains("resourcePack.runtime_failure"), "{message}");
}

/// The effects come after everything drawn over the world (hand, fire, water, totem, 3D crosshair) and after the image
/// taken for the icon of the world, and none of it is drawn again over them. There is no frame without a window: the
/// order is read in the source. The fire and the totem were drawn over the effects, the icon taken with them.
#[test]
fn effects_are_applied_over_the_hand_and_the_screen_overlays() {
    let source = include_str!("../render/frame.rs").replace("\r\n", "\n");
    let place = |text: &str| source.find(text).unwrap_or_else(|| panic!("no longer there: {text}"));
    let start = place("        if post {\n");
    let branch = &source[start..start + source[start..].find("\n        }\n").expect("end")];
    let order = ["self.encode_hand_and_screen_effects(", "self.encode_world_icon_copy(", "self.post_fx.run("];
    let places = order.map(|text| branch.find(text).unwrap_or_else(|| panic!("not in the branch: {text}")));
    assert!(places.is_sorted(), "{places:?}");
    let after = &source[place("    fn encode_hand_and_interface(")..];
    let after = &after[..after.find("\n    }\n").expect("end")];
    assert!(after.contains("if !post {\n            self.encode_hand_and_screen_effects("), "{after}");
}
