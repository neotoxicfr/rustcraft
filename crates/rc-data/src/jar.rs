//! Index of the game's jar, built once per process and shared: the entries of the base pack
//! (`data/**`) and the English language (`assets/minecraft/lang/en_us.json`), decompressed only
//! once. Registries, recipes, advancements, generation (two readers), the server's
//! language, world creation and `/reload` borrow the same bytes (`Arc`) instead of reopening
//! the jar each on their own (five openings and four copies of the same JSONs per singleplayer opening).
//!
//! The jar of a version is immutable: the cache key (path, size, modification date)
//! is enough to recognise a replaced jar, which is then re-read.
//!
//! Switches (read once):
//! - `RUSTCRAFT_OPT_JARINDEX=0`: each reader re-reads the jar as before (old path);
//! - `RUSTCRAFT_OPT_JARIO=file|read|mmap`: unbuffered file (old), jar read in one block into
//!   memory, or memory-mapped;
//! - `RUSTCRAFT_OPT_JARFILTER=0`: each entry is opened (local header read) before sorting by name;
//! - `RUSTCRAFT_OPT_JARPAR=0/1`: decompression of the retained entries on several threads.

use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// English language, the only `assets/` resource read by the integrated server.
pub const EN_US: &str = "assets/minecraft/lang/en_us.json";

/// Entry retained by the index.
pub fn retained(name: &str) -> bool {
    name.starts_with("data/") || name == EN_US
}

/// Content of an entry: text (UTF-8 checked once) or binary (`.nbt` templates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blob {
    Text(Arc<str>),
    Bin(Arc<[u8]>),
}

impl Blob {
    fn new(v: Vec<u8>) -> Blob {
        match String::from_utf8(v) {
            Ok(s) => Blob::Text(Arc::from(s)),
            Err(e) => Blob::Bin(Arc::from(e.into_bytes())),
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Blob::Text(t) => t.as_bytes(),
            Blob::Bin(b) => b,
        }
    }

    /// Shared bytes (no copy: an `Arc<str>` reads as an `Arc<[u8]>`).
    pub fn bytes(&self) -> Arc<[u8]> {
        match self {
            Blob::Text(t) => Arc::<[u8]>::from(t.clone()),
            Blob::Bin(b) => b.clone(),
        }
    }

    /// Shared text, `None` if the entry is not valid UTF-8.
    pub fn text(&self) -> Option<Arc<str>> {
        match self {
            Blob::Text(t) => Some(t.clone()),
            Blob::Bin(_) => None,
        }
    }
}

/// Retained entries of the jar, by name (`BTreeMap` order).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct JarIndex {
    files: BTreeMap<String, Blob>,
    /// Retained entries that are unreadable (decompression or checksum): name → message.
    failed: BTreeMap<String, String>,
    /// First entry whose header is unreadable (only without a filter: with a filter, the
    /// non-retained entries are never opened).
    broken: Option<String>,
}

impl JarIndex {
    pub fn files(&self) -> &BTreeMap<String, Blob> {
        &self.files
    }

    pub fn get(&self, name: &str) -> Option<&Blob> {
        self.files.get(name)
    }

    /// Retained entries whose read failed (strict readers fail as before).
    pub fn failed(&self) -> &BTreeMap<String, String> {
        &self.failed
    }

    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Entries whose name starts with `prefix` (`BTreeMap` range, no full walk).
    pub fn with_prefix<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a String, &'a Blob)> + 'a {
        self.files.range::<str, _>((std::ops::Bound::Included(prefix), std::ops::Bound::Unbounded)).take_while(move |(k, _)| k.starts_with(prefix))
    }

    /// Decompressed bytes kept (memory report).
    pub fn bytes_len(&self) -> usize {
        self.files.values().map(|b| b.as_bytes().len()).sum()
    }
}

/// Failure to open the jar: I/O (file missing…) or invalid archive.
#[derive(Debug)]
pub enum JarError {
    Io(std::io::Error),
    Zip(String),
}

impl std::fmt::Display for JarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JarError::Io(e) => write!(f, "{e}"),
            JarError::Zip(e) => write!(f, "{e}"),
        }
    }
}

/// Reading the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Io {
    /// Unbuffered file (old path: two system calls per header).
    File,
    /// Jar read in one block (jar size in memory for the duration of the read).
    Read,
    /// Memory-mapped jar (system cache pages, no extra private memory).
    Mmap,
}

/// Settings of a read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opts {
    pub io: Io,
    /// Sort by name before opening the entry (otherwise each entry is opened, as before).
    pub filter: bool,
    /// Decompression threads (1: on the calling thread). Ignored with `Io::File`.
    pub threads: usize,
}

/// Shared index in service (default); `RUSTCRAFT_OPT_JARINDEX=0`: each reader re-reads the jar.
pub fn enabled() -> bool {
    crate::opt_switch!("RUSTCRAFT_OPT_JARINDEX")
}

/// Process settings (switches read once).
pub fn opts() -> Opts {
    static C: OnceLock<Opts> = OnceLock::new();
    *C.get_or_init(|| {
        let io = match crate::env_flags::read_os("RUSTCRAFT_OPT_JARIO").as_deref().and_then(std::ffi::OsStr::to_str) {
            Some("0" | "file") => Io::File,
            Some("mmap") => Io::Mmap,
            Some("read") => Io::Read,
            _ => DEFAULT_IO,
        };
        // Parallel decompression on by default (micro-bench `examples/jar.rs`).
        let par = crate::opt_switch!("RUSTCRAFT_OPT_JARPAR");
        let filter = crate::opt_switch!("RUSTCRAFT_OPT_JARFILTER");
        Opts { io, filter, threads: if par { rayon::current_num_threads() } else { 1 } }
    })
}

/// Default I/O mode (micro-bench `examples/jar.rs`, see `docs/perf.md`): mapped on Windows, where
/// [`open_for_map`] keeps writers off during the read; read in one block elsewhere, where nothing does.
const DEFAULT_IO: Io = if cfg!(windows) { Io::Mmap } else { Io::Read };

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

fn key(path: &Path) -> Result<Key, JarError> {
    let m = std::fs::metadata(path).map_err(JarError::Io)?;
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Ok(Key { path, len: m.len(), modified: m.modified().ok() })
}

/// Jar index for this process: built on first call (settings from [`opts`]), then
/// shared. A failure is not kept (the next call retries).
pub fn index(path: &Path) -> Result<Arc<JarIndex>, JarError> {
    static CACHE: Mutex<Vec<(Key, Arc<JarIndex>)>> = Mutex::new(Vec::new());
    let k = key(path)?;
    // The lock is held during construction: two threads opening the same jar at the same
    // time (generator and main thread) do only one read.
    let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, i)) = c.iter().find(|(kk, _)| *kk == k) {
        return Ok(i.clone());
    }
    let t = std::time::Instant::now();
    let i = Arc::new(build(path, opts())?);
    if crate::env_flag!("RUSTCRAFT_JARLOG") {
        eprintln!(
            "jar: index of {} entries ({:.1} MB) in {:.1} ms",
            i.files.len(),
            i.bytes_len() as f64 / 1e6,
            t.elapsed().as_secs_f64() * 1e3
        );
    }
    c.retain(|(kk, _)| kk.path != k.path);
    c.push((k, i.clone()));
    Ok(i)
}

/// Reading the jar's bytes through a memory mapping.
#[derive(Clone)]
struct Mapped(Arc<memmap2::Mmap>);

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Opens the jar to be mapped. On Windows no other handle may write to it while this one is open
/// (readers, and replacement by renaming, stay allowed) and a mapped file cannot be truncated, so
/// the mapped bytes stay those of the opening; the opening fails while a writer holds the jar.
fn open_for_map(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_DELETE: u32 = 4;
        o.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    o.open(path)
}

#[allow(unsafe_code)]
fn map(f: &std::fs::File) -> std::io::Result<memmap2::Mmap> {
    // SAFETY: on Windows `f` comes from `open_for_map` and stays open for the whole read: no other
    // handle can write to the jar and a mapped file cannot be truncated, so the bytes do not change
    // under the read. Elsewhere nothing keeps a writer off and the mapping is used only when chosen
    // explicitly (`RUSTCRAFT_OPT_JARIO=mmap`, see `DEFAULT_IO`): a jar rewritten in place during the
    // read would give inconsistent bytes, or a fault if it were truncated.
    unsafe { memmap2::Mmap::map(f) }
}

/// Builds the index of a jar (no cache).
pub fn build(path: &Path, o: Opts) -> Result<JarIndex, JarError> {
    let zip_err = |e: zip::result::ZipError| JarError::Zip(e.to_string());
    match o.io {
        Io::File => {
            let f = std::fs::File::open(path).map_err(JarError::Io)?;
            let mut z = zip::ZipArchive::new(f).map_err(zip_err)?;
            Ok(serial(&mut z, o.filter))
        }
        Io::Read => {
            let b: Arc<[u8]> = std::fs::read(path).map_err(JarError::Io)?.into();
            let z = zip::ZipArchive::new(std::io::Cursor::new(b)).map_err(zip_err)?;
            Ok(parallel(z, o))
        }
        Io::Mmap => {
            // Refused while another handle writes to the jar: read in one block instead (that
            // path reports a missing or unreadable file itself).
            // `f` stays open until the end of the arm, after the read.
            let Ok(f) = open_for_map(path) else { return build(path, Opts { io: Io::Read, ..o }) };
            let m = Mapped(Arc::new(map(&f).map_err(JarError::Io)?));
            let z = zip::ZipArchive::new(std::io::Cursor::new(m)).map_err(zip_err)?;
            Ok(parallel(z, o))
        }
    }
}

fn read_entry<R: Read + Seek>(z: &mut zip::ZipArchive<R>, i: usize) -> Result<Vec<u8>, String> {
    let mut e = z.by_index(i).map_err(|e| e.to_string())?;
    let mut v = Vec::with_capacity(e.size() as usize);
    e.read_to_end(&mut v).map_err(|e| e.to_string())?;
    Ok(v)
}

/// Reading on the calling thread, in archive order.
fn serial<R: Read + Seek>(z: &mut zip::ZipArchive<R>, filter: bool) -> JarIndex {
    let mut out = JarIndex::default();
    for i in 0..z.len() {
        if !filter {
            // Old order: entry opened (local header read) then name examined.
            if let Err(e) = z.by_index(i) {
                out.broken.get_or_insert_with(|| format!("entry {i}: {e}"));
                continue;
            }
        }
        let Some(Ok(name)) = z.name_for_index(i) else { continue };
        if !retained(&name) {
            continue;
        }
        let name = name.into_owned();
        match read_entry(z, i) {
            Ok(v) => {
                out.files.insert(name, Blob::new(v));
            }
            Err(e) => {
                out.failed.insert(name, e);
            }
        }
    }
    out
}

/// Retained entries split into contiguous slices, one cloned archive (shared central directory)
/// per slice; results stored by name, identical to the serial read.
fn parallel<R: Read + Seek + Clone + Send + Sync>(mut z: zip::ZipArchive<R>, o: Opts) -> JarIndex {
    if o.threads <= 1 || !o.filter {
        return serial(&mut z, o.filter);
    }
    use rayon::prelude::*;
    let picked: Vec<(usize, String)> = (0..z.len())
        .filter_map(|i| match z.name_for_index(i) {
            Some(Ok(n)) if retained(&n) => Some((i, n.into_owned())),
            _ => None,
        })
        .collect();
    // Slices of at least 256 entries: beyond that, waking more threads costs more than it
    // gains (micro-bench, loaded machine: 16 and 32 threads slower than 4 to 8).
    let chunk = picked.len().div_ceil(o.threads * 4).max(256);
    type Part = Vec<(String, Result<Vec<u8>, String>)>;
    let parts: Vec<Part> = picked
        .par_chunks(chunk)
        .map(|c| {
            let mut z = z.clone();
            c.iter().map(|(i, n)| (n.clone(), read_entry(&mut z, *i))).collect()
        })
        .collect();
    let mut out = JarIndex::default();
    for (name, r) in parts.into_iter().flatten() {
        match r {
            Ok(v) => {
                out.files.insert(name, Blob::new(v));
            }
            Err(e) => {
                out.failed.insert(name, e);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Client jar of the target version; absent: test ignored, except with `RUSTCRAFT_OPT_REQUIRE=1`.
    fn jar() -> Option<PathBuf> {
        let p = crate::locate(crate::game::VERSION).ok().map(|i| i.client_jar).filter(|p| p.is_file());
        if p.is_none() && crate::env_str!("RUSTCRAFT_OPT_REQUIRE") == Some("1") {
            panic!("client jar not found (RUSTCRAFT_OPT_REQUIRE=1)");
        }
        p
    }

    /// Reference reader, independent of the module: each entry opened by its name.
    fn reference(path: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        let mut out = BTreeMap::new();
        for n in names {
            if n.starts_with("data/") || n == EN_US {
                let mut v = Vec::new();
                z.by_name(&n).unwrap().read_to_end(&mut v).unwrap();
                out.insert(n, v);
            }
        }
        out
    }

    fn digest(i: &JarIndex) -> String {
        use sha1::Digest;
        let mut h = sha1::Sha1::new();
        for (k, v) in &i.files {
            h.update(k.as_bytes());
            h.update([0]);
            h.update((v.as_bytes().len() as u64).to_le_bytes());
            h.update(v.as_bytes());
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Expected fingerprint (sorted names + bytes) of the retained entries of the game's jar, and their
    /// count (26.4.1; the 26.3 code gives the same on that jar, measured).
    const EXPECTED: (&str, usize) = ("ffdf908efccded71ffd6ace4343ab14a49cb3cd1", 10853);

    #[test]
    fn all_modes_give_the_same_index() {
        let Some(p) = jar() else { return };
        let want = reference(&p);
        let modes = [
            Opts { io: Io::File, filter: false, threads: 1 },
            Opts { io: Io::File, filter: true, threads: 1 },
            Opts { io: Io::Read, filter: true, threads: 1 },
            Opts { io: Io::Read, filter: true, threads: 8 },
            Opts { io: Io::Read, filter: false, threads: 8 },
            Opts { io: Io::Mmap, filter: true, threads: 1 },
            Opts { io: Io::Mmap, filter: true, threads: 8 },
        ];
        let first = build(&p, modes[0]).unwrap();
        for o in modes {
            let i = build(&p, o).unwrap();
            assert!(i.failed.is_empty() && i.broken.is_none(), "{o:?}: unreadable entries {:?}", i.failed);
            let got: BTreeMap<String, Vec<u8>> =
                i.files.iter().map(|(k, v)| (k.clone(), v.as_bytes().to_vec())).collect();
            assert_eq!(got.len(), want.len(), "{o:?}: number of entries");
            assert!(got == want, "{o:?}: content differs from the reference reader");
            assert_eq!(i, first, "{o:?}: index differs (text / binary)");
        }
        let d = digest(&first);
        eprintln!("jar index: fingerprint {d} ({} entries)", first.files.len());
        assert!(
            (d.as_str(), first.files.len()) == EXPECTED,
            "fingerprint {d} ({}) instead of {EXPECTED:?}: record it in jar.rs if the jar changed",
            first.files.len()
        );
    }

    /// Removes the folder at the end of the test, even if it fails (`rc_testdata::scratch`
    /// depends on this crate).
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A two-entry jar in a fresh folder.
    fn small_jar(tag: &str) -> (Gone, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rc-jar-{tag}-{}", std::process::id()));
        let gone = Gone(dir.clone());
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("small.jar");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for (name, text) in [("data/a.json", "{}"), ("assets/b.png", "x")] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, text.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        (gone, p)
    }

    /// While the jar is open for mapping no other handle may write to it, so the mapped bytes
    /// cannot change under the read; readers stay allowed.
    #[cfg(windows)]
    #[test]
    fn mapped_jar_keeps_writers_off() {
        let (_gone, p) = small_jar("writers");
        let f = open_for_map(&p).unwrap();
        assert!(std::fs::File::open(&p).is_ok(), "a reader is refused");
        assert!(std::fs::OpenOptions::new().write(true).open(&p).is_err(), "a writer is let in while mapped");
        drop(f);
        assert!(std::fs::OpenOptions::new().write(true).open(&p).is_ok(), "the jar stays locked");
    }

    /// A jar someone holds open for writing is still read (in one block), with the same index.
    #[test]
    fn jar_open_for_writing_is_still_indexed() {
        let (_gone, p) = small_jar("held");
        let want = build(&p, Opts { io: Io::File, filter: true, threads: 1 }).unwrap();
        assert_eq!(want.files.keys().collect::<Vec<_>>(), ["data/a.json"]);
        let _writer = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        assert_eq!(build(&p, Opts { io: Io::Mmap, filter: true, threads: 2 }).unwrap(), want);
    }

    #[test]
    fn shared_index_and_range() {
        let Some(p) = jar() else { return };
        let a = index(&p).unwrap();
        let b = index(&p).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "the jar is re-read on the second call");
        let pre = "data/minecraft/worldgen/noise/";
        let by_range: Vec<&String> = a.with_prefix(pre).map(|(k, _)| k).collect();
        let by_scan: Vec<&String> = a.files.keys().filter(|k| k.starts_with(pre)).collect();
        assert!(!by_scan.is_empty());
        assert_eq!(by_range, by_scan);
        assert!(a.get(EN_US).and_then(Blob::text).is_some(), "English language absent");
        assert!(a.files.values().any(|b| matches!(b, Blob::Bin(_))), "no binary template");
    }

    #[test]
    fn missing_jar_io_error() {
        let e = index(Path::new("missing.jar")).unwrap_err();
        assert!(matches!(e, JarError::Io(_)));
    }
}
