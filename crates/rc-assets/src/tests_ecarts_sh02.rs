//! Reading of the packs by the shader scan (`rc-pack-shaders`): layers, archives, identifiers and integers.

use std::io::Write;

use serde_json::json;

use crate::source::testkit::dir;
use crate::source::{Source, parse_id, read_int};

/// Archive whose declared checksums and sizes are wrong, in its two lists: the game's archive reader never looks at them
/// (checked with the game's Java), some servers count on it to protect their pack.
#[test]
fn wrong_checksums_and_sizes_do_not_hide_a_file() {
    use zip::CompressionMethod::{Deflated, Stored};
    let path = dir("checksum", &[]).join("pack.zip");
    let meta = r#"{"pack":{"description":"t","min_format":104,"max_format":104}}"#;
    let long = "a texture ".repeat(100);
    let files = [("pack.mcmeta", meta), ("assets/minecraft/a.txt", "short"), ("assets/minecraft/b.txt", &long)];
    for method in [Stored, Deflated] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            let options = zip::write::SimpleFileOptions::default().compression_method(method);
            zip.start_file(name, options).expect("entry");
            zip.write_all(text.as_bytes()).expect("content");
        }
        let good = zip.finish().expect("zip").into_inner();
        for wrong_checksum in [false, true] {
            for size in [None, Some(0), Some(3), Some(99_999), Some(0xffff_fff0)] {
                let mut bytes = good.clone();
                rc_testdata::falsify_zip(&mut bytes, wrong_checksum, size);
                std::fs::write(&path, bytes).expect("archive");
                let case = format!("{method:?}, wrong checksum: {wrong_checksum}, size {size:?}");
                let pack = Source::zip(&path).expect("archive").as_pack();
                for (name, text) in files {
                    assert_eq!(pack.read(name).as_deref(), Some(text.as_bytes()), "{name}, {case}");
                }
                assert_eq!(crate::packs::read_root(&path, "pack.mcmeta").as_deref(), Some(meta.as_bytes()), "{case}");
            }
        }
    }
}

/// Folders of a pack, in any namespace, root and overlays.
#[test]
fn folders_of_a_pack() {
    let meta = br#"{"pack":{"description":"t","min_format":104,"max_format":104},
        "overlays":{"entries":[{"directory":"over","min_format":104,"max_format":104}]}}"#;
    let has = |name: &str, files: &[(&str, &[u8])]| Source::dir(&dir(name, files)).as_pack().has_folder(&["shaders"]);
    assert!(has("folder-root", &[("assets/mine/shaders/a.vsh", b"")]));
    assert!(has("folder-overlay", &[("pack.mcmeta", meta), ("over/assets/minecraft/shaders/a.vsh", b"")]));
    assert!(!has("folder-inactive", &[("over/assets/minecraft/shaders/a.vsh", b"")]), "folder not declared");
    assert!(!has("folder-deep", &[("assets/minecraft/textures/shaders/a.png", b""), ("shaders/a.vsh", b"")]));
    assert!(!has("folder-empty", &[]));
}

#[test]
fn identifiers() {
    assert_eq!(parse_id("a/b.glsl").as_deref(), Some("minecraft:a/b.glsl"));
    assert_eq!(parse_id(":a").as_deref(), Some("minecraft:a"));
    assert_eq!(parse_id("my.pack:a").as_deref(), Some("my.pack:a"));
    for wrong in ["..:a", "A", "a b", "a:b:c", "a/b:c"] {
        assert_eq!(parse_id(wrong), None, "{wrong}");
    }
}

/// A number too large for 32 bits keeps its low bits: colours are often written without a sign.
#[test]
fn integers() {
    let whole =
        [json!(-1), json!(4_294_967_295_u32), json!(4_278_190_080_u32), json!(5_000_000_000_i64), json!(u64::MAX), json!(1e40)];
    let want = [-1, -1, -16_777_216, 705_032_704, -1, 0].map(Some);
    assert_eq!(whole.each_ref().map(read_int), want);
    assert_eq!([json!(2.9), json!(-2.9), json!(4_294_967_295.5)].each_ref().map(read_int), [2, -2, -1].map(Some));
    assert_eq!([json!(true), json!("1"), json!(null)].each_ref().map(read_int), [None; 3]);
}
