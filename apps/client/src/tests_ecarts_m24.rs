//! Notices of the singleplayer world's storage: the notification of a chunk not read or not
//! written, and the report written beside it.

use super::*;

fn failure(load: bool) -> ChunkFailure {
    ChunkFailure {
        load,
        level: "My world".into(),
        dimension: "minecraft:the_nether".into(),
        storage: "entities",
        chunk: (-3, 12),
        error: "decompression: bad data".into(),
    }
}

/// One notification for the reads, one for the writes, with the position of the chunk.
#[test]
fn a_failed_chunk_is_named_in_its_notice() {
    let (read, title) = notice(&failure(true));
    let expected = |key| {
        let mut c = Component::translate(key, vec![Arg::Text("[-3, 12]".into())]);
        c.style.color = Some(0xFF5555);
        c
    };
    assert_eq!(title, expected("chunk.toast.loadFailure"));
    let (write, title) = notice(&failure(false));
    assert_eq!(title, expected("chunk.toast.saveFailure"));
    assert_ne!(read, write);
}

/// The report: the crash report's layout under its own title, the chunk's section before the
/// system's.
#[test]
fn the_report_describes_the_chunk() {
    let system = [("Minecraft Version".to_owned(), rc_data::game::VERSION.to_owned())];
    let text = report(&failure(false), &system, "2026-12-23 10:00:00", 3);
    let want = format!(
        "---- Minecraft Chunk IO Error Report ----\n// The disk said no.\n\n\
         Time: 2026-12-23 10:00:00\nDescription: Chunk save failure\n\n\
         decompression: bad data\n\n\n\
         A detailed walkthrough of the error, its code path and all known details is as follows:\n{}\n\n\
         -- Chunk Info --\nDetails:\n\tLevel: My world\n\tDimension: minecraft:the_nether\n\
         \tStorage: entities\n\tPosition: [-3, 12]\n\n\
         -- System Details --\nDetails:\n\tMinecraft Version: {}",
        "-".repeat(87),
        rc_data::game::VERSION
    );
    assert_eq!(text, want);
    assert!(report(&failure(true), &system, "t", 0).contains("Description: Chunk load failure\n"));
}

/// Its file: in the folder given, created if missing, named after the world and the date.
#[test]
fn the_report_is_written_in_the_debug_folder() {
    let dir = std::env::temp_dir().join(format!("rc-m24-report-{}", std::process::id()));
    let dir = rc_testdata::scratch(dir).join("debug");
    let path = write_report(&dir, &ChunkFailure { level: "a.b".into(), ..failure(true) }).expect("written");
    let name = path.file_name().expect("name").to_string_lossy().into_owned();
    assert!(name.starts_with("chunk-a_b-") && name.ends_with("-server.txt"), "{name}");
    assert_eq!(path.parent(), Some(dir.as_path()));
    assert!(std::fs::read_to_string(&path).expect("report").contains("\tLevel: a.b\n"));
}
