//! Real out-of-repository data for tests and benches: version cache and reference
//! capture of the official client. Everything returns `None` if they are absent: the tests
//! depending on them are then skipped, except under `RUSTCRAFT_OPT_REQUIRE=1` (integration bench,
//! equivalence proofs) where missing data is an explicit failure.

use std::path::{Path, PathBuf};

use rc_data::{Bound, Phase, VersionData};
use rc_proto::Reader;
use rc_proto::varint::{peek_varint, read_varint};

pub use rc_data::game::VERSION;
/// Protocol number of [`VERSION`]: the only captures whose packet identifiers mean anything here.
use rc_data::game::PROTOCOL;

/// `RUSTCRAFT_OPT_REQUIRE=1`: out-of-repository data is required.
pub fn required() -> bool {
    rc_data::env_str!("RUSTCRAFT_OPT_REQUIRE") == Some("1")
}

/// `None` → test ignored (message), or failure if the data is required.
pub fn need<T>(v: Option<T>, what: &str) -> Option<T> {
    if v.is_none() {
        assert!(!required(), "missing data: {what} (RUSTCRAFT_OPT_REQUIRE=1)");
        eprintln!("missing data: {what}, test skipped");
    }
    v
}

/// Rewrites what both lists of an archive declare for each of its files: the checksum made wrong, the uncompressed size
/// replaced. The archive has no comment, no zip64 field, and no content that looks like a header.
pub fn falsify_zip(bytes: &mut [u8], wrong_checksum: bool, size: Option<u32>) {
    for (mark, checksum) in [(b"PK\x01\x02", 16), (b"PK\x03\x04", 14)] {
        let entries: Vec<usize> = bytes.windows(4).enumerate().filter(|(_, w)| w == mark).map(|(at, _)| at).collect();
        assert!(!entries.is_empty(), "not an archive");
        for at in entries.into_iter().map(|at| at + checksum) {
            bytes[at] ^= if wrong_checksum { 0xff } else { 0 };
            if let Some(size) = size {
                bytes[at + 8..at + 12].copy_from_slice(&size.to_le_bytes());
            }
        }
    }
}

/// Empties `dir` and hands it back; it is removed again when the calling test's thread ends, even
/// if the test fails (a failed assertion skips the erasing at the end of the test: these folders,
/// worlds often, piled up by the hundreds in the temporary folder). Each test runs on its own
/// thread, whose locals (server, open files) are gone by then.
///
/// The folder belongs to this process: a name that does not end with the process id gets it, two
/// runs of the same test at once would otherwise erase each other's files. Use the returned path.
/// Panics if older content cannot be erased, the test would read it as its own.
pub fn scratch(dir: PathBuf) -> PathBuf {
    use std::cell::RefCell;
    struct Folders(Vec<PathBuf>);
    impl Drop for Folders {
        fn drop(&mut self) {
            for d in &self.0 {
                let _ = std::fs::remove_dir_all(d);
            }
        }
    }
    thread_local! {
        static FOLDERS: RefCell<Folders> = const { RefCell::new(Folders(Vec::new())) };
    }
    let pid = format!("-{}", std::process::id());
    let name = dir.file_name().expect("scratch folder name").to_string_lossy();
    let dir = if name.ends_with(&pid) { dir } else { dir.with_file_name(format!("{name}{pid}")) };
    if let Err(e) = std::fs::remove_dir_all(&dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        panic!("scratch folder {} not emptied: {e}", dir.display());
    }
    FOLDERS.with(|f| f.borrow_mut().0.push(dir.clone()));
    dir
}

/// Version data from the local cache (without preparation).
pub fn version_data() -> Option<VersionData> {
    need(rc_data::load_cached(VERSION), "game data cache")
}

/// Folder of the values the probes of `tools/extractor/reference` read in the game
/// (`RUSTCRAFT_WORLDGEN_REF`, otherwise `%LOCALAPPDATA%\rustcraft-re\<version>\worldgen-ref`), `None`
/// if it is absent. Panics if another version of the game wrote them.
pub fn worldgen_reference() -> Option<PathBuf> {
    let default = || {
        Some(PathBuf::from(rc_data::env_os!("LOCALAPPDATA")?).join("rustcraft-re").join(VERSION).join("worldgen-ref"))
    };
    let dir = rc_data::env_os!("RUSTCRAFT_WORLDGEN_REF").map(PathBuf::from).or_else(default);
    let dir = need(dir.filter(|d| d.is_dir()), "worldgen probe references (RUSTCRAFT_WORLDGEN_REF)")?;
    if let Err(e) = written_by(&dir, VERSION) {
        panic!("{e}");
    }
    Some(dir)
}

/// The version `probe.py` leaves beside the values it had written, against `wanted`.
fn written_by(dir: &Path, wanted: &str) -> Result<(), String> {
    match std::fs::read_to_string(dir.join("version.txt")) {
        Ok(found) if found.trim() == wanted => Ok(()),
        Ok(found) => Err(format!("{}: values of the game {}, not {wanted}", dir.display(), found.trim())),
        Err(e) => Err(format!("{}: values of an unknown version of the game (version.txt: {e})", dir.display())),
    }
}

/// A recorded packet (format `docs/specs/capture.md`).
pub struct Record<'a> {
    pub to_server: bool,
    /// 0 handshake, 1 status, 2 login, 3 configuration, 4 play.
    pub phase: u8,
    /// VarInt identifier + body, decompressed.
    pub packet: &'a [u8],
}

/// The biggest capture of [`VERSION`] available (the game session, not a simple ping).
pub fn reference_capture() -> Option<Vec<u8>> {
    let captures = || Some(PathBuf::from(rc_data::env_os!("LOCALAPPDATA")?).join("rustcraft-re").join("captures"));
    need(captures().and_then(|dir| find_capture(&dir)), "reference capture")
}

/// Biggest readable capture of `dir` recorded with [`PROTOCOL`].
fn find_capture(dir: &Path) -> Option<Vec<u8>> {
    let mut captures: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "rccap"))
        .map(|e| (e.metadata().map_or(0, |m| m.len()), e.path()))
        .collect();
    captures.sort_unstable_by(|a, b| b.cmp(a));
    captures
        .iter()
        .filter_map(|(_, path)| std::fs::read(path).ok())
        .find(|bytes| announced_protocol(bytes) == Some(PROTOCOL))
}

/// Protocol number the client announces in the first packet of a session.
fn announced_protocol(bytes: &[u8]) -> Option<i32> {
    let (first, _) = record_at(bytes.starts_with(HEADER).then_some(bytes)?, HEADER.len())?;
    let mut rd = Reader::new((first.to_server && first.phase == 0).then_some(first.packet)?);
    (read_varint(&mut rd).ok()? == 0).then(|| read_varint(&mut rd).ok())?
}

const HEADER: &[u8] = b"RCCAP\x00\x00\x01";

/// Panics if the capture is not whole (recorder stopped, or still writing).
pub fn records(bytes: &[u8]) -> Vec<Record<'_>> {
    assert!(bytes.starts_with(HEADER), "capture header");
    let mut out = Vec::new();
    let mut p = HEADER.len();
    while p < bytes.len() {
        let Some((record, end)) = record_at(bytes, p) else {
            panic!("capture cut short or damaged: record at byte {p} of {}", bytes.len());
        };
        out.push(record);
        p = end;
    }
    out
}

/// Record starting at byte `at`, and where the next one starts; `None` if it is not whole.
fn record_at(bytes: &[u8], at: usize) -> Option<(Record<'_>, usize)> {
    // Time (8 bytes, unused), direction and phase, then the packet behind its length.
    let (&[to_server, phase], rest) = bytes.get(at + 8..)?.split_first_chunk()?;
    let (len, n) = peek_varint(rest).ok()??;
    let packet = rest.get(n..)?.get(..usize::try_from(len).ok()?)?;
    Some((Record { to_server: to_server == 1, phase, packet }, at + 10 + n + packet.len()))
}

/// Body (after the identifier) of the server → client play packets named `name`.
pub fn play_packets(cap: &[u8], data: &VersionData, name: &str) -> Vec<Vec<u8>> {
    let Some(id) = data.packet_id(Phase::Play, Bound::ToClient, name) else { return Vec::new() };
    records(cap)
        .into_iter()
        .filter(|r| !r.to_server && r.phase == 4)
        .filter_map(|r| {
            let mut rd = Reader::new(r.packet);
            (read_varint(&mut rd).ok()? == id).then(|| rd.rest().to_vec())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Capture holding `records` (sent by the client, phase, packet).
    fn capture(records: &[(bool, u8, &[u8])]) -> Vec<u8> {
        let mut out = HEADER.to_vec();
        for &(to_server, phase, packet) in records {
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&[u8::from(to_server), phase]);
            rc_proto::varint::write_varint(&mut out, packet.len() as i32);
            out.extend_from_slice(packet);
        }
        out
    }

    /// Session opened with `protocol`, followed by a play packet of `size` bytes.
    fn session(protocol: i32, size: usize) -> Vec<u8> {
        let mut hello = vec![0];
        rc_proto::varint::write_varint(&mut hello, protocol);
        capture(&[(true, 0, &hello), (false, 4, &vec![7; size])])
    }

    fn folder(name: &str) -> PathBuf {
        let dir = scratch(std::env::temp_dir().join(format!("rc-testdata-{name}")));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn panic_message(f: impl FnOnce() + std::panic::UnwindSafe) -> String {
        *std::panic::catch_unwind(f).expect_err("panic expected").downcast::<String>().expect("message")
    }

    #[test]
    fn protocol_is_the_one_of_the_version() {
        let Some(data) = version_data() else { return };
        assert_eq!(data.protocol, PROTOCOL);
    }

    /// Two runs of a test naming a fixed folder: the second must not erase the files of the first.
    #[test]
    fn scratch_folder_belongs_to_the_process() {
        let shared = folder("shared").join("packs");
        std::fs::create_dir_all(&shared).unwrap();
        let other_run = shared.join("pack.mcmeta");
        std::fs::write(&other_run, b"{}").unwrap();
        let mine = scratch(shared);
        assert!(other_run.is_file(), "files of the other run erased");
        std::fs::create_dir_all(mine.join("old")).unwrap();
        assert_eq!(scratch(mine.clone()), mine, "a name with the process id is kept");
        assert!(!mine.exists(), "emptied");
    }

    /// What cannot be erased (here a file where the folder goes) is reported, never handed back.
    #[test]
    fn scratch_reports_a_folder_it_cannot_empty() {
        let busy = folder("busy").join(format!("world-{}", std::process::id()));
        std::fs::write(&busy, b"old").unwrap();
        let message = panic_message(|| drop(scratch(busy.clone())));
        assert!(message.contains(&busy.display().to_string()), "{message}");
    }

    /// A longer session of another version is not the reference: its identifiers name other packets.
    #[test]
    fn capture_of_another_protocol_is_never_chosen() {
        let dir = folder("protocol");
        let wanted = session(PROTOCOL, 100);
        std::fs::write(dir.join("1.rccap"), session(PROTOCOL + 1, 5000)).unwrap();
        std::fs::write(dir.join("2.rccap"), vec![0; 4000]).unwrap();
        assert!(find_capture(&dir).is_none());
        std::fs::write(dir.join("3.rccap"), &wanted).unwrap();
        std::fs::write(dir.join("4.rccap"), session(PROTOCOL, 10)).unwrap();
        assert!(find_capture(&dir) == Some(wanted));
    }

    /// The biggest file held by another program: the next one is used.
    #[cfg(windows)]
    #[test]
    fn unreadable_capture_leaves_room_for_the_next() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = folder("unreadable");
        let (big, small) = (session(PROTOCOL, 5000), session(PROTOCOL, 100));
        std::fs::write(dir.join("big.rccap"), &big).unwrap();
        std::fs::write(dir.join("small.rccap"), &small).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("big.rccap")).unwrap();
        assert!(find_capture(&dir) == Some(small));
        drop(held);
        assert!(find_capture(&dir) == Some(big));
    }

    /// Values of another version of the game, or of one nobody wrote down, are never compared with.
    #[test]
    fn worldgen_values_of_another_version_are_refused() {
        let dir = folder("worldgen-version");
        assert!(written_by(&dir, "26.4.1").unwrap_err().contains("unknown version"));
        std::fs::write(dir.join("version.txt"), "26.3\n").unwrap();
        assert!(written_by(&dir, "26.4.1").unwrap_err().contains("values of the game 26.3, not 26.4.1"));
        std::fs::write(dir.join("version.txt"), "26.4.1\n").unwrap();
        assert_eq!(written_by(&dir, "26.4.1"), Ok(()));
    }

    /// Cut inside its last record (time, direction, length, packet), a capture is refused with the
    /// place of that record.
    #[test]
    fn capture_cut_short_names_the_incomplete_record() {
        let whole = session(PROTOCOL, 200);
        assert_eq!(records(&whole).len(), 2);
        let last = whole.len() - 200 - 2 - 10;
        assert_eq!(records(&whole[..last]).len(), 1);
        for end in [last + 1, last + 9, last + 10, last + 11, whole.len() - 1] {
            let message = panic_message(|| drop(records(&whole[..end])));
            assert!(message.contains(&format!("record at byte {last} of {end}")), "{message}");
        }
        let mut negative = whole[..last + 10].to_vec();
        rc_proto::varint::write_varint(&mut negative, -1);
        assert!(panic_message(|| drop(records(&negative))).contains("damaged"));
    }
}
