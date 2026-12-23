//! Reading of the packs by the shader scan (`rc-pack-shaders`): layers, archives, identifiers and integers.

use std::io::Write;

use serde_json::json;

use crate::source::testkit::dir;
use crate::source::{Source, parse_id, read_int};

/// Archive whose checksums are all wrong, in its two lists: the game's archive reader never compares them (checked with
/// the game's Java), some servers count on it to protect their pack.
#[test]
fn a_wrong_checksum_does_not_hide_a_file() {
    let path = dir("checksum", &[]).join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("zip"));
    let meta = r#"{"pack":{"description":"t","min_format":97,"max_format":97}}"#;
    let long = "a texture ".repeat(100);
    let files = [("pack.mcmeta", meta), ("assets/minecraft/a.txt", "short"), ("assets/minecraft/b.txt", &long)];
    for (name, text) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).expect("entry");
        zip.write_all(text.as_bytes()).expect("content");
    }
    zip.finish().expect("zip");
    let mut bytes = std::fs::read(&path).expect("archive");
    for (mark, checksum) in [(b"PK\x01\x02", 16), (b"PK\x03\x04", 14)] {
        let entries: Vec<usize> = bytes.windows(4).enumerate().filter(|(_, w)| w == mark).map(|(at, _)| at).collect();
        assert_eq!(entries.len(), files.len());
        entries.into_iter().for_each(|at| bytes[at + checksum] ^= 0xff);
    }
    std::fs::write(&path, bytes).expect("archive");
    let pack = Source::zip(&path).expect("archive").as_pack();
    for (name, text) in files {
        assert_eq!(pack.read(name).as_deref(), Some(text.as_bytes()), "{name}");
    }
    assert_eq!(crate::packs::read_root(&path, "pack.mcmeta").as_deref(), Some(meta.as_bytes()));
}

/// Folders of a pack, in any namespace, root and overlays.
#[test]
fn folders_of_a_pack() {
    let meta = br#"{"pack":{"description":"t","min_format":97,"max_format":97},
        "overlays":{"entries":[{"directory":"over","min_format":97,"max_format":97}]}}"#;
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
        [json!(-1), json!(4_294_967_295_u32), json!(4_278_190_080_u32), json!(5_000_000_000_i64), json!(u64::MAX)];
    let want = [-1, -1, -16_777_216, 705_032_704, -1].map(Some);
    assert_eq!(whole.each_ref().map(read_int), want);
    assert_eq!([json!(2.9), json!(-2.9), json!(4_294_967_295.5)].each_ref().map(read_int), [2, -2, -1].map(Some));
    assert_eq!([json!(true), json!("1"), json!(null)].each_ref().map(read_int), [None; 3]);
}
