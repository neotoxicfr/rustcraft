//! Every sprite of an atlas, read like the game: what it leaves out, what it cuts, and how it reduces it. The game's
//! answers were recorded with `tools/extractor/atlas_oracle` on the same pack.

use std::path::PathBuf;

use crate::atlas::{Sprite, sprites};
use crate::source::testkit::{dir, stack};
use crate::texture::Image;

/// A picture with something different in every pixel, `alpha` for its transparency.
fn picture(width: u32, height: u32, alpha: fn(u32, u32) -> u8) -> Vec<u8> {
    let colour = |x: u32, y: u32| [(x * 13 + y * 7) as u8, ((x * 5) ^ (y * 3)) as u8, (x + y * 11) as u8, alpha(x, y)];
    let pixels: Vec<u8> = (0..width * height).flat_map(|i| colour(i % width, i / width)).collect();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header().expect("header").write_image_data(&pixels).expect("pixels");
    out
}

fn full(_: u32, _: u32) -> u8 {
    255
}

/// Leaves: holes, and a half-transparent edge.
fn holes(x: u32, y: u32) -> u8 {
    match (x * y + x) % 5 {
        0 | 1 => 0,
        2 => 120,
        _ => 255,
    }
}

const BLOCKS: &str = r#"{"sources": [
    {"type": "directory", "source": "block", "prefix": "block/"},
    {"type": "directory", "source": "extra", "prefix": "item/of_"},
    {"type": "single", "resource": "mine:block/leaves", "sprite": "mine:renamed"},
    {"type": "single", "resource": "mine:no/such", "sprite": "mine:absent"},
    {"type": "unstitch", "resource": "mine:block/grid", "divisor_x": 4, "divisor_y": 8, "regions": [
        {"sprite": "mine:cut", "x": 1, "y": 2, "width": 2, "height": 4},
        {"sprite": "mine:out", "x": 3, "y": 2, "width": 2, "height": 4}]},
    {"type": "paletted_permutations", "textures": ["mine:block/key"], "palette_key": "mine:key",
     "permutations": {"red": "mine:red", "short": "mine:short", "none": "mine:none"}},
    {"type": "filter", "pattern": {"namespace": "mine", "path": "block/hidden.*"}}]}"#;

const GUI: &str = r#"{"sources": [{"type": "directory", "source": "panel", "prefix": ""}]}"#;

/// Files of `mine` with an `.mcmeta` that only matters for its values.
const METAS: &[(&str, &str)] = &[
    ("block/anim_decimals", r#"{"animation": {"frametime": 2.9, "frames": [0, {"index": 2.0, "time": 3.7}, 1, 7]}}"#),
    ("block/anim_single", r#"{"animation": {"height": 48.0}}"#),
    ("block/bad_animation_null", r#"{"animation": null}"#),
    ("block/bad_blur", r#"{"texture": {"blur": 1}}"#),
    ("block/bad_frame", r#"{"animation": {"frames": [0, -1]}}"#),
    ("block/bad_frames", r#"{"animation": {"frames": {"index": 1}}}"#),
    ("block/bad_json", r#"{"animation": "#),
    ("block/bad_root", "[]"),
    ("block/bad_size", r#"{"animation": {"height": 0}}"#),
    ("block/bad_strategy", r#"{"texture": {"mipmap_strategy": "none"}}"#),
    ("block/bad_time", r#"{"animation": {"frames": [{"index": 0, "time": 0}, 1]}}"#),
    ("block/bad_tall", r#"{"animation": {"height": 32}}"#),
    (
        "block/nulls",
        r#"{"animation": {"width": null, "frames": null, "interpolate": null}, "texture": {"clamp": null}}"#,
    ),
    ("block/unknown", r#"{"gui": {"scaling": 3}, "other": 1}"#),
];

const PANELS: &[(&str, &str)] = &[
    (
        "panel/bad_border",
        r#"{"type": "nine_slice", "width": 8, "height": 8, "border": {"left": 1, "top": 1, "right": 1}}"#,
    ),
    ("panel/bad_middle", r#"{"type": "nine_slice", "width": 8, "height": 8, "border": 4}"#),
    ("panel/bad_tile", r#"{"type": "tile", "width": 8}"#),
    ("panel/bad_type", r#"{"type": "minecraft:tile", "width": 8, "height": 8}"#),
    ("panel/bad_zero", r#"{"type": "nine_slice", "width": 8, "height": 8, "border": 0}"#),
    (
        "panel/nine",
        r#"{"type": "nine_slice", "width": 8, "height": 8, "border": {"left": 0, "top": 7, "right": 7, "bottom": 0}}"#,
    ),
    ("panel/nine_all", r#"{"type": "nine_slice", "width": 8, "height": 8, "border": 3, "stretch_inner": true}"#),
    ("panel/stretch", r#"{"type": "stretch"}"#),
    ("panel/tile", r#"{"type": "tile", "width": 8, "height": 8}"#),
];

fn pack(test: &str) -> PathBuf {
    let strip = picture(16, 48, holes);
    let texture = |path: &str| format!("assets/mine/textures/{path}.png");
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("assets/minecraft/atlases/blocks.json".into(), BLOCKS.into()),
        ("assets/minecraft/atlases/gui.json".into(), GUI.into()),
        (texture("block/grid"), picture(32, 64, full)),
        (texture("block/hidden_one"), picture(16, 16, full)),
        (texture("block/key"), picture(16, 16, holes)),
        (texture("block/leaves"), picture(16, 16, holes)),
        (texture("block/not_a_picture"), b"text".to_vec()),
        (texture("extra/leaves"), picture(16, 16, holes)),
        (texture("palettes/key"), picture(4, 4, full)),
        (texture("palettes/red"), picture(4, 4, |x, y| (x * 60 + y) as u8)),
        (texture("palettes/short"), picture(4, 2, full)),
    ];
    for (path, meta) in [
        ("grid", r#"{"animation": {"width": 16, "height": 16, "interpolate": true}}"#),
        ("mip_dark", r#"{"texture": {"mipmap_strategy": "dark_cutout"}}"#),
        ("mip_mean", r#"{"texture": {"mipmap_strategy": "mean"}}"#),
        ("mip_strict", r#"{"texture": {"mipmap_strategy": "strict_cutout", "alpha_cutoff_bias": 0.2}}"#),
    ] {
        files.push((format!("{}.mcmeta", texture(&format!("block/{path}"))), meta.into()));
        if path != "grid" {
            files.push((texture(&format!("block/{path}")), picture(32, 16, holes)));
        }
    }
    for (path, meta) in METAS {
        files.extend([(texture(path), strip.clone()), (format!("{}.mcmeta", texture(path)), (*meta).into())]);
    }
    for (path, scaling) in PANELS {
        let meta = format!(r#"{{"gui": {{"scaling": {scaling}}}}}"#);
        files.extend([(texture(path), strip.clone()), (format!("{}.mcmeta", texture(path)), meta.into())]);
    }
    let files: Vec<(&str, &[u8])> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.as_slice())).collect();
    dir(test, &files)
}

/// Fingerprint of the levels, as the program that asked the game makes it.
fn print(levels: &[Image]) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for image in levels {
        let size = format!("{}x{}\n", image.width, image.height);
        for b in size.as_bytes().iter().chain(&image.rgba) {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// Name, size of a frame, different frames that the animation shows, levels.
fn line(sprite: &Sprite, levels: u32) -> String {
    let frames = sprite.animation.as_ref().map_or_else(
        || "-".to_owned(),
        |animation| {
            let mut shown: Vec<u32> = Vec::new();
            for (frame, _) in &animation.frames {
                if !shown.contains(frame) {
                    shown.push(*frame);
                }
            }
            format!("{shown:?}")
        },
    );
    format!("{} {}x{} {frames} {}", sprite.name, sprite.width, sprite.height, print(&sprite.levels(levels)))
}

/// Sprites of the atlas `id`, by name. The missing texture comes twice in that of the blocks: an area is out of its image.
fn read(id: &str, levels: u32) -> Vec<String> {
    let name = id.replace(':', "-");
    let assets = stack(&[&pack(&format!("{name}-pack"))], &dir(&format!("{name}-game"), &[]));
    let mut read: Vec<_> = sprites(&assets, id).expect("sprites").iter().map(|s| line(s, levels)).collect();
    read.sort();
    read
}

#[test]
fn the_sprites_of_a_pack_are_those_of_the_game() {
    let expected: &[&str] = &[
        "mine:block/anim_decimals 16x16 [0, 2, 1] 16efaef17c2b8f9c",
        "mine:block/anim_single 16x48 - 16efaef17c2b8f9c",
        "mine:block/grid 16x16 [0, 1, 2, 3, 4, 5, 6, 7] 50ed1a7121762831",
        "mine:block/key 16x16 - 75ee2ac8d2f43ba7",
        "mine:block/key_red 16x16 - 3ea70586d0d38733",
        "mine:block/leaves 16x16 - 75ee2ac8d2f43ba7",
        "mine:block/mip_dark 32x16 - 59ec12e324f070d8",
        "mine:block/mip_mean 32x16 - 3a006d674a0ebf89",
        "mine:block/mip_strict 32x16 - 6f77743ddd77b188",
        "mine:block/nulls 16x16 [0, 1, 2] 16efaef17c2b8f9c",
        "mine:block/unknown 16x48 - 16efaef17c2b8f9c",
        "mine:cut 16x32 - d4e953513ff88993",
        "mine:item/of_leaves 16x16 - ba2469f943952430",
        "mine:renamed 16x16 - 75ee2ac8d2f43ba7",
        "minecraft:missingno 16x16 - f1df89e6b7483520",
        "minecraft:missingno 16x16 - f1df89e6b7483520",
    ];
    assert_eq!(read("minecraft:blocks", 4), expected);
}

/// The stretching of the interface sprites is read with them, and refuses them like the rest.
#[test]
fn the_sprites_of_the_interface_need_a_conforming_stretching() {
    let expected: &[&str] = &[
        "mine:nine 16x48 - 6c246c6d78b8bae6",
        "mine:nine_all 16x48 - 6c246c6d78b8bae6",
        "mine:stretch 16x48 - 6c246c6d78b8bae6",
        "mine:tile 16x48 - 6c246c6d78b8bae6",
        "minecraft:missingno 16x16 - b060e498affa2295",
    ];
    assert_eq!(read("minecraft:gui", 0), expected);
}

/// A source that makes a name with a forbidden character: the game fails to load its resources.
#[test]
fn a_name_that_is_not_an_identifier_fails_the_load() {
    let game = |test: &str, prefix: &str| {
        let sources = format!(r#"{{"sources": [{{"type": "directory", "source": "block", "prefix": "{prefix}"}}]}}"#);
        let stone = picture(16, 16, full);
        let files: [(&str, &[u8]); 2] = [
            ("assets/minecraft/atlases/blocks.json", sources.as_bytes()),
            ("assets/minecraft/textures/block/stone.png", &stone),
        ];
        let read = sprites(&stack(&[], &dir(test, &files)), "minecraft:blocks");
        read.map(|sprites| sprites.iter().map(|s| s.name.clone()).collect::<Vec<_>>())
    };
    assert_eq!(game("atlas-sh13-name", "b/").expect("sprites"), ["minecraft:missingno", "minecraft:b/stone"]);
    assert!(game("atlas-sh13-bad-name", "B/").expect_err("name").contains("minecraft:B/stone"));
}
