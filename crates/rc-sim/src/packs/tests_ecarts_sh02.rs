//! Archived data packs whose declared checksums and sizes are wrong: read all the same, like the game.

use super::*;

#[test]
fn wrong_checksums_and_sizes_do_not_hide_a_file() {
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-sim-falsified-{}", std::process::id())));
    std::fs::create_dir_all(&root).expect("folder");
    let path = root.join("p.zip");
    let long = format!("{{\"a\":\"{}\"}}", "text ".repeat(100));
    let files: [(&str, &[u8]); 3] = [
        ("data/x/recipe/a.json", long.as_bytes()),
        ("data/x/structure/b.nbt", b"\x1f\x8b, not a text"),
        ("data/x/notes.txt", b"not a listed kind"),
    ];
    for method in [zip::CompressionMethod::Stored, zip::CompressionMethod::Deflated] {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, content) in files {
            z.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).expect("entry");
            std::io::Write::write_all(&mut z, content).expect("content");
        }
        let good = z.finish().expect("archive").into_inner();
        for (wrong_checksum, size) in [(false, None), (true, None), (false, Some(3)), (true, Some(0)), (true, Some(99_999))] {
            let mut bytes = good.clone();
            rc_testdata::falsify_zip(&mut bytes, wrong_checksum, size);
            std::fs::write(&path, bytes).expect("archive");
            let case = format!("{method:?}, wrong checksum: {wrong_checksum}, size {size:?}");
            let listed: Vec<_> = zip_files(&path).collect();
            assert_eq!(listed, [files[0], files[1]].map(|(name, content)| (name.to_owned(), Arc::from(content))), "{case}");
            for (name, content) in files {
                assert_eq!(zip_entry(&path, name).as_deref(), Some(content), "{name}, {case}");
            }
        }
    }
}
