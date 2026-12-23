//! Atlases of two dimensions compared with those of the game: what it answers was recorded with
//! `tools/extractor/atlas_oracle`, which has the installed game place its own images, then pieces of any size.

use rc_assets::Assets;
use rc_testdata::{VERSION, need};

use crate::{Atlas, AtlasSettings, Piece, SPRITE_BLOCK, stitch};

/// FNV-1a, as in the program that asked the game.
struct Print(u64);

impl Print {
    fn new() -> Print {
        Print(0xcbf2_9ce4_8422_2325)
    }

    fn add(&mut self, bytes: impl AsRef<[u8]>) {
        for b in bytes.as_ref() {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    }
}

/// The numbers `tools/extractor/atlas_oracle` draws, one after the other.
struct Draws(i32);

impl Draws {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 as u32 >> 16) % bound
    }
}

/// Pieces of any size in atlases of any size, more than half of them too small: same places, or same refusal.
#[test]
fn pieces_of_any_size_go_where_the_game_puts_them() {
    let (mut all, mut failed) = (Print::new(), 0);
    for case in 0..3000 {
        let mut draws = Draws(case);
        let side = 64 << draws.next(5);
        let (levels, anisotropy, count) = (draws.next(5), draws.next(6), 1 + draws.next(60));
        let length = |draws: &mut Draws| {
            if draws.next(3) == 0 { 1 + draws.next(70) } else { 1 << draws.next(7) }
        };
        let boxes: Vec<(String, u32, u32)> = (0..count)
            .map(|i| {
                let (width, height) = (length(&mut draws), length(&mut draws));
                let (namespace, letter) = (draws.next(4), char::from(b'a' + draws.next(26) as u8));
                (format!("n{namespace}:{letter}/{i}"), width, height)
            })
            .collect();
        let pieces: Vec<_> =
            boxes.iter().map(|(name, width, height)| Piece { name, width: *width, height: *height }).collect();
        match stitch(&pieces, levels, anisotropy, side) {
            Ok(placement) => {
                all.add(format!("{}x{}\n", placement.width, placement.height));
                for (rank, x, y) in placement.places {
                    all.add(format!("{}\t{x}\t{y}\t{}\n", pieces[rank].name, placement.margin));
                }
            }
            Err(rank) => {
                let Piece { name, width, height } = pieces[rank];
                all.add(format!(
                    "Unable to fit: {name} - size: {width}x{height} - Maybe try a lower resolution resourcepack?\n"
                ));
                failed += 1;
            }
        }
    }
    assert_eq!((failed, format!("{:016x}", all.0)), (1737, "76db59986f59df50".to_owned()));
}

/// Atlas, levels asked, exponent of the anisotropic filtering, then the answer of the game: width, height, levels,
/// number of sprites, and the fingerprints of their places, of the blocks of the sprite programs and of the pixels.
type Answer = (&'static str, u32, u32, [u32; 4], [u64; 3]);

#[rustfmt::skip]
const GAME: &[Answer] = &[
    ("banner_patterns", 0, 0, [1024, 512, 0, 45], [0x4c284570e3d24a16, 0x2ce7ab9eeac98fd9, 0xb5f4dc0e30472ab8]),
    ("banner_patterns", 0, 1, [1024, 512, 0, 45], [0x4c284570e3d24a16, 0x2ce7ab9eeac98fd9, 0xb5f4dc0e30472ab8]),
    ("banner_patterns", 0, 2, [1024, 512, 0, 45], [0x9a65754adfa98c44, 0xd73438bc833cbc49, 0xb5f4dc0e30472ab8]),
    ("banner_patterns", 0, 3, [1024, 512, 0, 45], [0x55323616dc20d6ee, 0x835d37b130d2d501, 0xb5f4dc0e30472ab8]),
    ("blocks", 0, 0, [1024, 512, 0, 1310], [0x8c27176fb80b27e9, 0xdc5178729c79109b, 0x8a3c5d572a25dc05]),
    ("blocks", 1, 0, [1024, 1024, 1, 1310], [0x43ebce91137c6254, 0x4cc8d4938c867f27, 0xddbe3629858ed86c]),
    ("blocks", 2, 0, [1024, 1024, 2, 1310], [0xa49f6890f1cb511c, 0x4f9006c7d217fe0f, 0x34f5c672a4959beb]),
    ("blocks", 3, 0, [2048, 1024, 3, 1310], [0xda7d512e720ac8f1, 0x40266cec2d9f43f7, 0xb05af8e5b8459083]),
    ("blocks", 4, 0, [2048, 2048, 4, 1310], [0x1d305090defa3da5, 0xd7f54e502da5f0ac, 0xfbccc6cb3eff563b]),
    ("blocks", 4, 1, [2048, 2048, 4, 1310], [0x1d305090defa3da5, 0xd7f54e502da5f0ac, 0xfbccc6cb3eff563b]),
    ("blocks", 4, 2, [4096, 4096, 4, 1310], [0x34ab6017fc415f38, 0x41db0268d045672c, 0xfbccc6cb3eff563b]),
    ("blocks", 4, 3, [8192, 4096, 4, 1310], [0x35c7112bae46c457, 0xfde267091c967e60, 0xfbccc6cb3eff563b]),
    ("celestials", 0, 0, [256, 128, 0, 11], [0xec3eb75a47c68098, 0x7d40f4d5f908cbd2, 0x6819a2f65ce7b5b5]),
    ("celestials", 0, 1, [256, 128, 0, 11], [0xec3eb75a47c68098, 0x7d40f4d5f908cbd2, 0x6819a2f65ce7b5b5]),
    ("celestials", 0, 2, [256, 128, 0, 11], [0xa7abb2db48a81e4a, 0x04ec2e48f59c649a, 0x6819a2f65ce7b5b5]),
    ("celestials", 0, 3, [256, 128, 0, 11], [0x5a2ef1e0a27e41b9, 0xabd15623f6e051e2, 0x6819a2f65ce7b5b5]),
    ("chests", 0, 0, [512, 512, 0, 23], [0x77058cb3efda0fa6, 0x3bc2acec427381da, 0x471b9048c566edc2]),
    ("chests", 0, 1, [512, 512, 0, 23], [0x77058cb3efda0fa6, 0x3bc2acec427381da, 0x471b9048c566edc2]),
    ("chests", 0, 2, [512, 512, 0, 23], [0x28c68e92497d1f77, 0x1a5c0bf422077ef7, 0x471b9048c566edc2]),
    ("chests", 0, 3, [512, 512, 0, 23], [0x340fb1c437e2d853, 0x8125fbfcb2ebea29, 0x471b9048c566edc2]),
    ("decorated_pot", 0, 0, [128, 128, 0, 26], [0x57d18d5376721d00, 0xac1a0f999b0d7bf3, 0x7f2c59fa0a0b6d8b]),
    ("decorated_pot", 0, 1, [128, 128, 0, 26], [0x57d18d5376721d00, 0xac1a0f999b0d7bf3, 0x7f2c59fa0a0b6d8b]),
    ("decorated_pot", 0, 2, [128, 128, 0, 26], [0x680496dcd8d0b894, 0xe0b6402796628eb7, 0x7f2c59fa0a0b6d8b]),
    ("decorated_pot", 0, 3, [256, 128, 0, 26], [0xc36c872b48b007be, 0x0f820081a2fbae14, 0x7f2c59fa0a0b6d8b]),
    ("gui", 0, 0, [1024, 1024, 0, 510], [0xc5600b9d1338e033, 0x1634b099646084f8, 0xc5a92c28cecd66c5]),
    ("gui", 0, 1, [1024, 1024, 0, 510], [0xc5600b9d1338e033, 0x1634b099646084f8, 0xc5a92c28cecd66c5]),
    ("gui", 0, 2, [1024, 1024, 0, 510], [0x393f77a233d7d263, 0x757fcc8dfe8f7107, 0xc5a92c28cecd66c5]),
    ("gui", 0, 3, [1024, 1024, 0, 510], [0x7f1f084b03eb7533, 0x08ad068f85bff9c2, 0xc5a92c28cecd66c5]),
    ("items", 0, 0, [1024, 512, 0, 896], [0x8399738157606964, 0x791dbb3e75b02388, 0xc343f84c62e6ae94]),
    ("items", 0, 1, [1024, 512, 0, 896], [0x8399738157606964, 0x791dbb3e75b02388, 0xc343f84c62e6ae94]),
    ("items", 0, 2, [1024, 512, 0, 896], [0x97ac2362f5f2400a, 0x79575cca587a60ff, 0xc343f84c62e6ae94]),
    ("items", 0, 3, [1024, 1024, 0, 896], [0x3d9c5ec8f9c630fa, 0x979c61922a7f3473, 0xc343f84c62e6ae94]),
    ("map_decorations", 0, 0, [128, 64, 0, 41], [0xb1c6e6dd024756ee, 0x87869477081337ae, 0x11b6646789ed33b5]),
    ("map_decorations", 0, 1, [128, 64, 0, 41], [0xb1c6e6dd024756ee, 0x87869477081337ae, 0x11b6646789ed33b5]),
    ("map_decorations", 0, 2, [128, 64, 0, 41], [0x0923d29fb5157391, 0x8cad974858232bfc, 0x11b6646789ed33b5]),
    ("map_decorations", 0, 3, [128, 128, 0, 41], [0xfef67495c1c6026f, 0x80158fabcd780ec5, 0x11b6646789ed33b5]),
    ("paintings", 0, 0, [512, 256, 0, 53], [0x647cd0cd02064ff7, 0x80c8d8578779c696, 0xd028fcd15ef3f678]),
    ("paintings", 0, 1, [512, 256, 0, 53], [0x647cd0cd02064ff7, 0x80c8d8578779c696, 0xd028fcd15ef3f678]),
    ("paintings", 0, 2, [512, 256, 0, 53], [0x9a02f96e80756f29, 0xb8f9b471d2cad1d5, 0xd028fcd15ef3f678]),
    ("paintings", 0, 3, [512, 256, 0, 53], [0xe500a6d9c38d69f3, 0xe3d3440740fc285e, 0xd028fcd15ef3f678]),
    ("particles", 0, 0, [512, 256, 0, 301], [0xcfa1342b9c8e6dc1, 0x8413a9b72d0efad7, 0xc843d5784847eca0]),
    ("particles", 0, 1, [512, 256, 0, 301], [0xcfa1342b9c8e6dc1, 0x8413a9b72d0efad7, 0xc843d5784847eca0]),
    ("particles", 0, 2, [512, 512, 0, 301], [0xab8a9d005c05e590, 0x952e7643fbba03f8, 0xc843d5784847eca0]),
    ("particles", 0, 3, [512, 512, 0, 301], [0x14d1b391e06b7db5, 0x4fe657d8c36c58f1, 0xc843d5784847eca0]),
    ("shield_patterns", 0, 0, [1024, 512, 0, 46], [0xd33891baaeae8435, 0xb651ee951813d2f8, 0x939bdd99ca50ed8b]),
    ("shield_patterns", 0, 1, [1024, 512, 0, 46], [0xd33891baaeae8435, 0xb651ee951813d2f8, 0x939bdd99ca50ed8b]),
    ("shield_patterns", 0, 2, [1024, 512, 0, 46], [0x27c6375ec80cef92, 0xa265996e9ae67049, 0x939bdd99ca50ed8b]),
    ("shield_patterns", 0, 3, [1024, 512, 0, 46], [0x0738d9874a5f6b3b, 0xa77909f0d78f413e, 0x939bdd99ca50ed8b]),
    ("shulker_boxes", 0, 0, [512, 512, 0, 19], [0x247734eb67d9d9e3, 0x4e70d94c8e748d76, 0x81ee7ce6ea04416a]),
    ("shulker_boxes", 0, 1, [512, 512, 0, 19], [0x247734eb67d9d9e3, 0x4e70d94c8e748d76, 0x81ee7ce6ea04416a]),
    ("shulker_boxes", 0, 2, [512, 512, 0, 19], [0x8e3f688df8fd5eaa, 0xb9ed9aab478e68cc, 0x81ee7ce6ea04416a]),
    ("shulker_boxes", 0, 3, [512, 512, 0, 19], [0xe1d9292f909ac8e1, 0xa267d1d5977f1f43, 0x81ee7ce6ea04416a]),
];

fn game() -> Option<Assets> {
    let install = need(rc_data::locate(VERSION).ok(), "installed game")?;
    Some(Assets::for_install(&install.client_jar, &[], None).expect("archive of the game"))
}

/// The twelve atlases of the game with its own images: places, margins, texture coordinates and reduced images.
#[test]
fn the_atlases_of_the_game_are_the_same() {
    let Some(assets) = game() else { return };
    for &(name, levels, anisotropy, sizes, prints) in GAME {
        let settings = AtlasSettings { levels, anisotropy, max_size: 16384 };
        let atlas = Atlas::load(&assets, &format!("minecraft:{name}"), settings).expect("atlas");
        let [mut places, mut blocks, mut pixels] = [Print::new(), Print::new(), Print::new()];
        for (sprite, placed) in &atlas.sprites {
            places.add(format!("{sprite}\t{}\t{}\t{}\t{}\n", placed.x, placed.y, placed.width, placed.height));
            for level in 0..=atlas.levels {
                blocks.add(atlas.block(placed, level));
            }
            for image in &placed.images {
                pixels.add(format!("{}x{}\n", image.width, image.height));
                pixels.add(&image.rgba);
            }
        }
        let found = [atlas.width, atlas.height, atlas.levels, atlas.sprites.len() as u32];
        assert_eq!((found, places.0), (sizes, prints[0]), "{name}, {levels} levels, anisotropy {anisotropy}: places");
        assert_eq!(blocks.0, prints[1], "{name}, {levels} levels, anisotropy {anisotropy}: blocks");
        assert_eq!(pixels.0, prints[2], "{name}, {levels} levels, anisotropy {anisotropy}: pixels");
    }
}

/// A small atlas of our own, by hand: texture coordinates without the margin, block of the sprite programs, frame of a
/// strip, name that the atlas does not have.
#[test]
fn a_small_atlas_by_hand() {
    let assets =
        small_game("small", &[("block/tall.png", 16, 32, "{\"animation\": {}}"), ("block/wide.png", 32, 16, "")]);
    let settings = AtlasSettings { levels: 4, anisotropy: 2, max_size: 16384 };
    let atlas = Atlas::load(&assets, "minecraft:blocks", settings).expect("atlas");
    // Margins of 16 << 1 points: wide 96 x 80, tall and missing 80 x 80, in this order. The atlas starts at 128 x 128,
    // grows to the right for the second one, then downwards.
    assert_eq!((atlas.width, atlas.height, atlas.margin, atlas.levels), (256, 256, 32, 4));
    let wide = atlas.sprite("minecraft:block/wide");
    assert_eq!((wide.x, wide.y), (0, 0));
    assert_eq!(atlas.uv(wide), [32.0 / 256.0, 32.0 / 256.0, 64.0 / 256.0, 48.0 / 256.0]);
    let tall = atlas.sprite("minecraft:block/tall");
    assert_eq!((tall.x, tall.y, tall.width, tall.height), (128, 0, 16, 16));
    assert_eq!((tall.frame(0), tall.frame(1)), ([0, 0], [0, 16]));
    assert_eq!(tall.animation.as_ref().map(|a| a.frames.len()), Some(2));
    let absent = atlas.sprite("minecraft:block/absent");
    assert_eq!((absent.x, absent.y, absent.width), (0, 128, 16));

    let block = atlas.block(tall, 3);
    let (floats, last) = block.split_at(136);
    let floats: Vec<f32> = floats.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let projection =
        [[2.0 / 32.0, 0.0, 0.0, 0.0], [0.0, 2.0 / 32.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [-1.0, -1.0, 0.0, 1.0]];
    let sprite = [[10.0, 0.0, 0.0, 0.0], [0.0, 10.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [16.0, 0.0, 0.0, 1.0]];
    assert_eq!(floats[..16], projection.concat());
    assert_eq!(floats[16..32], sprite.concat());
    assert_eq!(floats[32..], [2.0, 2.0]);
    assert_eq!((last, block.len()), (&[3, 0, 0, 0, 0, 0, 0, 0][..], SPRITE_BLOCK));
}

/// What makes the game fail to load its resources: no room left, a strip that shows a single frame.
#[test]
fn what_the_game_fails_to_load_is_refused() {
    let settings = AtlasSettings { levels: 4, anisotropy: 0, max_size: 256 };
    let load = |assets: &Assets| Atlas::load(assets, "minecraft:blocks", settings);
    let four = ["a", "b", "c", "d"].map(|n| format!("block/{n}.png"));
    let files: Vec<_> = four.iter().map(|name| (name.as_str(), 128, 64, "")).collect();
    assert!(load(&small_game("room", &files[..1])).is_ok());
    let error = load(&small_game("no-room", &files)).expect_err("no room");
    assert!(error.contains("no room for minecraft:block/c (128x64)"), "{error}");

    let still = |meta| load(&small_game("strip", &[("block/strip.png", 16, 32, meta)]));
    assert!(still("").is_ok());
    let error = still("{\"animation\": {\"frames\": [1]}}").expect_err("strip");
    assert!(error.contains("minecraft:block/strip is larger than its only frame"), "{error}");
}

/// A game whose only atlas is that of the blocks, with these images (path, width, height, `.mcmeta`).
fn small_game(test: &str, images: &[(&str, u32, u32, &str)]) -> Assets {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-atlas-{test}")));
    let write = |path: &str, bytes: &[u8]| {
        let file = root.join("assets/minecraft").join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, bytes).expect("write");
    };
    write("atlases/blocks.json", br#"{"sources": [{"type": "directory", "source": "block", "prefix": "block/"}]}"#);
    for &(path, width, height, meta) in images {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, width, height);
        encoder.set_color(png::ColorType::Rgba);
        let pixels = vec![200; (width * height * 4) as usize];
        encoder.write_header().expect("header").write_image_data(&pixels).expect("pixels");
        write(&format!("textures/{path}"), &png);
        if !meta.is_empty() {
            write(&format!("textures/{path}.mcmeta"), meta.as_bytes());
        }
    }
    Assets::new(vec![rc_assets::Source::dir(&root)])
}
