//! Animated sprites of the atlases drawn in a text. The atlas and its sprites are written here.

use super::*;

/// `n` frames of one pixel, one above the other: frame `i` has the red `100 × i`.
fn strip(n: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, 1, u32::from(n));
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let pixels: Vec<u8> = (0..n).flat_map(|i| [100 * i, 0, 0, 255]).collect();
    encoder.write_header().expect("header").write_image_data(&pixels).expect("pixels");
    out
}

#[test]
fn an_animated_icon_of_a_text_follows_the_clock_of_the_textures() {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m33-text-{}", std::process::id())));
    let sources = r#"{"sources":[{"type":"directory","source":"block","prefix":"block/"}]}"#;
    let slow = r#"{"animation":{"interpolate":true,"frametime":4}}"#;
    let files: [(&str, &[u8]); 6] = [
        ("atlases/blocks.json", sources.as_bytes()),
        ("textures/block/fire.png", &strip(2)),
        ("textures/block/fire.png.mcmeta", br#"{"animation":{}}"#),
        ("textures/block/still.png", &strip(1)),
        ("textures/block/slow.png", &strip(2)),
        ("textures/block/slow.png.mcmeta", slow.as_bytes()),
    ];
    for (name, bytes) in files {
        let path = root.join("assets/minecraft").join(name);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, bytes).expect("write");
    }
    let assets = rc_assets::Assets::new(vec![rc_assets::source::Source::dir(&root)]);
    let load = |sprite: &str, ticks| atlas_pixels(&assets, "minecraft:blocks", sprite, ticks).expect("sprite");
    let mut objects = TextObjects::new(&rc_assets::gui::GuiAtlas {
        image: Image { width: 1, height: 1, rgba: vec![0; 4] },
        sprites: HashMap::new(),
    });

    // First drawn at tick 4: the frame that the block of the world shows.
    let (first, fire) = load("minecraft:block/fire", 4);
    assert_eq!((first.len(), first[0]), ((TEXT_OBJECT_SIZE * TEXT_OBJECT_SIZE * 4) as usize, 0));
    assert_eq!(load("block/fire", 5).0[0], 100);
    objects.obj_anims[3] = fire;
    let red = |objects: &mut TextObjects, slot, ticks| objects.next_pixels(slot, ticks).map(|p| p[0]);
    assert_eq!(red(&mut objects, 3, 4), None, "same frame: nothing to write");
    assert_eq!(red(&mut objects, 3, 5), Some(100));
    assert_eq!(red(&mut objects, 3, 5), None, "drawn twice in a frame");
    // Not drawn for a while: it comes back on the frame of the moment.
    assert_eq!(red(&mut objects, 3, 1005), None);
    assert_eq!(red(&mut objects, 3, 2000), Some(0));

    // A fade is written again at every tick.
    objects.obj_anims[4] = load("block/slow", 0).1;
    assert_eq!([1, 2, 2, 4].map(|t| red(&mut objects, 4, t)), [Some(25), Some(50), None, Some(100)]);

    // A still sprite is never written again.
    let (still, anim) = load("block/still", 7);
    assert_eq!((still[3], anim.is_none()), (255, true));
    assert_eq!(red(&mut objects, 5, 8), None);
    let _ = std::fs::remove_dir_all(root);
}
