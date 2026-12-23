//! Atlases of two dimensions drawn by the card, on Vulkan and on DX12, with the sprite programs of the installed game or
//! of a pack: every texel of every level compared with what the rules of the game give.

use std::path::Path;

use rc_assets::Assets;
use rc_assets::source::Source;
use rc_assets::texture::Image;
use rc_data::shader_table::ShaderTable;
use rc_pack_shaders::{Atlas, AtlasSettings, Judge, Sources};
use rc_testdata::{VERSION, need};

use super::atlas::{SpriteAtlas, SpritePrograms, settings};
use super::tests::write;
use crate::options::Options;

/// The card of this machine through each system it has (software ones do not count).
pub(super) fn cards() -> Vec<(wgpu::Backend, wgpu::Device, wgpu::Queue)> {
    cards_within(wgpu::Limits::default())
}

/// The same, as if it could do no more than `limits`.
pub(super) fn cards_within(limits: wgpu::Limits) -> Vec<(wgpu::Backend, wgpu::Device, wgpu::Queue)> {
    crate::render::upload::tests::gpu_serial();
    let one = |backends| {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = backends;
        let power_preference = wgpu::PowerPreference::HighPerformance;
        let options = wgpu::RequestAdapterOptions { power_preference, ..Default::default() };
        let adapter = pollster::block_on(wgpu::Instance::new(desc).request_adapter(&options)).ok()?;
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return None;
        }
        // Those the client asks for, that the shaders of packs use.
        let features = wgpu::Features::POLYGON_MODE_LINE | wgpu::Features::FLOAT32_BLENDABLE;
        let desc = wgpu::DeviceDescriptor {
            required_features: adapter.features() & features,
            required_limits: limits.clone(),
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).expect("device");
        Some((adapter.get_info().backend, device, queue))
    };
    let all: Vec<_> = [wgpu::Backends::VULKAN, wgpu::Backends::DX12].into_iter().filter_map(one).collect();
    need((!all.is_empty()).then_some(all), "hardware GPU adapter").unwrap_or_default()
}

/// Shaders of the installed game under a pack with these files, and what builds them.
fn shaders(test: &str, files: &[(&str, &str)]) -> Option<(Judge, ShaderTable, Sources)> {
    let install = need(rc_data::locate(VERSION).ok(), "installed game")?;
    let table = need(rc_data::shader_table(VERSION).ok(), "pipelines of the installed game")?;
    let judge = need(Judge::open(&install), "compiler of the installed game")?;
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-sprites-{test}")));
    write(&pack, files);
    let assets = Assets::for_install(&install.client_jar, &[pack], None).expect("game and pack");
    Some((judge, table, rc_pack_shaders::scan(&assets).expect("a shader of the pack").sources))
}

/// A pack that has a shader, but not one of those of the atlases.
const ANOTHER: &[(&str, &str)] = &[("assets/minecraft/shaders/core/mine.fsh", "void main() {}\n")];

const BLIT: &str = "assets/minecraft/shaders/core/animate_sprite_blit.fsh";

/// Shows the image with its colours in another order, and the second value of the frame as its transparency.
const TURNED: &str = "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(std140) uniform Globals { vec4 first; };
uniform sampler2D Sprite;
layout(location = 1) in vec2 at;
layout(location = 0) out vec4 o;
void main() { o = vec4(textureLod(Sprite, at, 0.0).gbr, first.y); }
";

/// Asks for more values of the frame than there are.
const TOO_MUCH: &str = "#version 330
#extension GL_ARB_separate_shader_objects : require
layout(std140) uniform Globals { vec4 all[9]; };
layout(location = 0) out vec4 o;
void main() { o = all[8]; }
";

/// Values of the frame: 48 bytes.
fn globals(device: &wgpu::Device) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    let values = [0.6f32, 0.2, 0.4, 0.8].map(f32::to_le_bytes).concat().repeat(3);
    let usage = wgpu::BufferUsages::UNIFORM;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &values, usage })
}

const BLINK: &str = r#"{"animation": {"frames": [{"index": 0, "time": 2}, 2, 2, {"index": 1, "time": 3}]}}"#;
const FLOW: &str = r#"{"animation": {"width": 16, "height": 16, "frametime": 3, "interpolate": true}}"#;

/// Atlas of the blocks of a small game of our own: still images of three sizes, an animated one, a blended one whose
/// frames are two by two.
fn blocks(test: &str) -> Atlas {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-atlas-app-{test}")));
    let list = r#"{"sources": [{"type": "directory", "source": "block", "prefix": "block/"}]}"#;
    let textures = Path::new("assets/minecraft/textures/block");
    write(&root, &[("assets/minecraft/atlases/blocks.json", list)]);
    write(&root.join(textures), &[("blink.png.mcmeta", BLINK), ("flow.png.mcmeta", FLOW)]);
    let mut noise = 7u32;
    for (name, width, height) in
        [("blink", 16, 48), ("flow", 32, 32), ("narrow", 8, 16), ("still", 16, 16), ("wide", 32, 16)]
    {
        let mut next = || {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 16) as u8
        };
        let pixels: Vec<u8> = (0..width * height * 4).map(|_| next()).collect();
        let file = std::fs::File::create(root.join(textures).join(format!("{name}.png"))).expect("file");
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().expect("header").write_image_data(&pixels).expect("pixels");
    }
    let settings = AtlasSettings { levels: 2, anisotropy: 2, max_size: 1024 };
    Atlas::load(&Assets::new(vec![Source::dir(&root)]), "minecraft:blocks", settings).expect("atlas")
}

/// What an animated image shows: a frame, the next one and its share in thousandths.
type Shown = (u32, u32, u32);

/// Texels of a level: every image from edge to edge of its margin, nothing elsewhere.
fn expected(atlas: &Atlas, level: u32, shown: &dyn Fn(&str) -> Shown) -> Image {
    let (width, height) = (atlas.width >> level, atlas.height >> level);
    let mut all = Image { width, height, rgba: vec![0; (width * height * 4) as usize] };
    let margin = atlas.margin >> level;
    for (name, sprite) in &atlas.sprites {
        let (frame, next, share) = shown(name);
        let image = &sprite.images[level as usize];
        let (w, h) = (sprite.width >> level, sprite.height >> level);
        for (x, y) in (0..h + 2 * margin).flat_map(|y| (0..w + 2 * margin).map(move |x| (x, y))) {
            let inside = |at: u32, side: u32| at.saturating_sub(margin).min(side - 1);
            let texel = |frame: u32| {
                let [left, top] = sprite.frame(frame).map(|n| n >> level);
                let i = ((top + inside(y, h)) * image.width + left + inside(x, w)) as usize * 4;
                &image.rgba[i..i + 4]
            };
            let to = (((sprite.y >> level) + y) * width + (sprite.x >> level) + x) as usize * 4;
            for (c, out) in all.rgba[to..to + 4].iter_mut().enumerate() {
                let (a, b, share) = (f32::from(texel(frame)[c]), f32::from(texel(next)[c]), share as f32 / 1000.0);
                *out = (a + (b - a) * share).round() as u8;
            }
        }
    }
    all
}

fn drawn(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, level: u32) -> Image {
    let size =
        wgpu::Extent3d { width: texture.width() >> level, height: texture.height() >> level, depth_or_array_layers: 1 };
    let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let copy = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * size.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { mip_level: level, ..texture.as_image_copy() },
        wgpu::TexelCopyBufferInfo {
            buffer: &copy,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    copy.map_async(wgpu::MapMode::Read, .., |result| result.expect("mapped"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("drawn");
    let bytes = copy.get_mapped_range(..).expect("mapped");
    let rows = bytes.chunks_exact(row as usize).flat_map(|r| &r[..size.width as usize * 4]);
    Image { width: size.width, height: size.height, rgba: rows.copied().collect() }
}

/// Every level of the atlas on the card. A blend may be off by one.
#[track_caller]
fn assert_drawn(what: &str, found: &dyn Fn(u32) -> Image, atlas: &Atlas, shown: &dyn Fn(&str) -> Shown) {
    for level in 0..=atlas.levels {
        let (found, expected) = (found(level), expected(atlas, level, shown));
        assert_eq!((found.width, found.height), (expected.width, expected.height));
        for (i, (a, b)) in found.rgba.iter().zip(&expected.rgba).enumerate() {
            let (x, y) = (i as u32 / 4 % found.width, i as u32 / 4 / found.width);
            assert!(a.abs_diff(*b) <= 1, "{what}, level {level}, column {x}, row {y}: {a} instead of {b}");
        }
    }
}

/// Every image at its place, its edges stretched over its margin, on every level; then the animated ones after each
/// tick, whatever the system.
#[test]
fn the_card_draws_the_atlas_of_the_game() {
    let Some((judge, table, sources)) = shaders("game", ANOTHER) else { return };
    let places = blocks("game");
    // Two ticks on the first frame, one on each of the two alike, three on the last.
    let blink = [0, 0, 2, 2, 1, 1, 1, 0, 0, 2];
    let flow = |tick: u32| (tick / 3 % 4, (tick / 3 + 1) % 4, [0, 333, 666][tick as usize % 3]);
    for (backend, device, queue) in cards() {
        let programs = SpritePrograms::new(&device, &judge, &table, &sources, &globals(&device)).expect("programs");
        let mut atlas = SpriteAtlas::new(&device, &queue, &programs, blocks("card")).expect("atlas");
        assert!(atlas.places.sprites.values().all(|sprite| sprite.images.is_empty()), "images kept in memory");
        for (tick, frame) in (0..).zip(blink) {
            if tick > 0 {
                let mut encoder = device.create_command_encoder(&Default::default());
                atlas.tick(&device, &programs, &mut encoder);
                queue.submit([encoder.finish()]);
            }
            let shown = |name: &str| match name {
                "minecraft:block/blink" => (frame, frame, 0),
                "minecraft:block/flow" => flow(tick),
                _ => (0, 0, 0),
            };
            let found = |level| drawn(&device, &queue, &atlas.texture, level);
            assert_drawn(&format!("{backend:?}, tick {tick}"), &found, &places, &shown);
        }
    }
}

/// The game draws the images of the atlases with the program of the pack, still and animated ones alike.
#[test]
fn a_pack_changes_how_the_atlas_is_drawn() {
    let Some((judge, table, sources)) = shaders("turned", &[(BLIT, TURNED)]) else { return };
    let mut places = blocks("turned");
    places.levels = 0;
    // The blended image goes through the other program, which stays that of the game.
    for (_, sprite) in places.sprites.iter_mut().filter(|(name, _)| *name != "minecraft:block/flow") {
        for texel in sprite.images[0].rgba.as_chunks_mut::<4>().0 {
            *texel = [texel[1], texel[2], texel[0], 51];
        }
    }
    for (backend, device, queue) in cards() {
        let programs = SpritePrograms::new(&device, &judge, &table, &sources, &globals(&device)).expect("programs");
        let atlas = SpriteAtlas::new(&device, &queue, &programs, blocks("turned-card")).expect("atlas");
        let found = |level| drawn(&device, &queue, &atlas.texture, level);
        let shown = |name: &str| if name == "minecraft:block/flow" { (0, 1, 0) } else { (0, 0, 0) };
        assert_drawn(&format!("{backend:?}"), &found, &places, &shown);
    }
}

/// A program we cannot feed, or an atlas too large for the card, is a refusal with its reason, not the end of the game.
#[test]
fn what_the_card_cannot_draw_is_refused() {
    let Some((judge, table, sources)) = shaders("too-much", &[(BLIT, TOO_MUCH)]) else { return };
    let Some((_, _, of_the_game)) = shaders("enough", ANOTHER) else { return };
    for (_, device, queue) in cards() {
        let globals = globals(&device);
        let programs = |sources| SpritePrograms::new(&device, &judge, &table, sources, &globals);
        let why = programs(&sources).err().expect("too much");
        assert!(why.contains("animate_sprite_blit: Globals"), "{why}");
        let mut places = blocks("too-large");
        places.width = device.limits().max_texture_dimension_2d * 2;
        let programs = programs(&of_the_game).expect("programs");
        assert!(SpriteAtlas::new(&device, &queue, &programs, places).is_err());
    }
}

/// The exponent of the anisotropic filtering counts only with that filtering, and the largest atlas is a power of two.
#[test]
fn the_choices_of_the_player_reach_the_atlas() {
    let chosen = |text: &str, limit| settings(&Options::parse(text), limit);
    let filtering = |n: u32| format!("mipmapLevels:3\ntextureFiltering:{n}\nmaxAnisotropyBit:3\n");
    assert_eq!(chosen(&filtering(2), 32768), AtlasSettings { levels: 3, anisotropy: 3, max_size: 16384 });
    assert_eq!(chosen(&filtering(1), 10000), AtlasSettings { levels: 3, anisotropy: 0, max_size: 8192 });
    assert_eq!(chosen("mipmapLevels:0\ntextureFiltering:0\n", 8192).levels, 0);
}
