//! Stacked resource sources: player packs (folders or zip) above the jar of the
//! version. The first one that owns a path wins (a pack's overlays before its root); the
//! filter of a pack hides the files of the lower packs. Nothing is copied to disk.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{Error, Result};

/// Shared file read by positioned reads (no common cursor): each clone has its own
/// position and buffer, the content stays on disk (system cache), not on our heap.
struct PosFile {
    file: Arc<std::fs::File>,
    len: u64,
    pos: u64,
    /// Read buffer: bytes starting at `buf_at`.
    buf: Vec<u8>,
    buf_at: u64,
}

const POS_BUF: usize = 64 * 1024;

impl Clone for PosFile {
    fn clone(&self) -> Self {
        PosFile { file: self.file.clone(), len: self.len, pos: self.pos, buf: Vec::new(), buf_at: 0 }
    }
}

#[cfg(windows)]
fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, buf, at)
}

#[cfg(unix)]
fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, at)
}

impl Read for PosFile {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let end = self.buf_at + self.buf.len() as u64;
        if self.pos < self.buf_at || self.pos >= end {
            // Large read: direct; small: through the buffer.
            if out.len() >= POS_BUF {
                let n = read_at(&self.file, out, self.pos)?;
                self.pos += n as u64;
                return Ok(n);
            }
            self.buf.resize(POS_BUF, 0);
            let n = read_at(&self.file, &mut self.buf, self.pos)?;
            self.buf.truncate(n);
            self.buf_at = self.pos;
            if n == 0 {
                return Ok(0);
            }
        }
        let off = (self.pos - self.buf_at) as usize;
        let n = out.len().min(self.buf.len() - off);
        out[..n].copy_from_slice(&self.buf[off..off + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for PosFile {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let p = match to {
            std::io::SeekFrom::Start(p) => Some(p),
            std::io::SeekFrom::End(d) => self.len.checked_add_signed(d),
            std::io::SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = p.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "negative position"))?;
        Ok(self.pos)
    }
}

enum Kind {
    /// Archive read from disk on demand; each read clones the index (shared).
    Zip(zip::ZipArchive<PosFile>),
    Dir(PathBuf),
    /// Launcher asset index: path (`assets/<ns>/…`) → object file by fingerprint.
    Index {
        objects: PathBuf,
        map: hashbrown::HashMap<String, String>,
    },
}

/// How to open a source (opening at first access for lazy sources).
enum Spec {
    Zip(PathBuf),
    Dir(PathBuf),
    Index(PathBuf, PathBuf),
}

/// Layers of a resource pack (read from its `pack.mcmeta` on opening): applicable overlay folders
/// (`dir/` prefixes, decreasing priority, before the root) and filter of the lower packs.
#[derive(Default)]
struct PackLayers {
    overlays: Vec<String>,
    filter: Option<crate::packs::Filter>,
}

struct Opened {
    kind: Kind,
    layers: PackLayers,
}

pub struct Source {
    pub name: String,
    spec: Spec,
    /// Player or server pack (overlays and filter read); false for the jar and the index.
    pack: bool,
    /// Opened source (`None`: unreadable), at first access if lazy.
    kind: std::sync::OnceLock<Option<Opened>>,
}

fn open_zip(path: &Path) -> Result<Kind> {
    crate::cache::trace(format_args!("opening jar/zip {}", path.display()));
    let file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let len = file.metadata().map_err(|e| Error::io(path, e))?.len();
    let reader = PosFile { file: Arc::new(file), len, pos: 0, buf: Vec::new(), buf_at: 0 };
    let archive = zip::ZipArchive::new(reader).map_err(|e| Error::Format(format!("{} : {e}", path.display())))?;
    Ok(Kind::Zip(archive))
}

fn open_index(index: &Path, objects: &Path) -> Result<Kind> {
    crate::cache::trace(format_args!("opening index {}", index.display()));
    let text = std::fs::read(index).map_err(|e| Error::io(index, e))?;
    let v: serde_json::Value =
        serde_json::from_slice(&text).map_err(|e| Error::Format(format!("{} : {e}", index.display())))?;
    let map = v["objects"]
        .as_object()
        .map(|o| o.iter().filter_map(|(k, e)| Some((format!("assets/{k}"), e["hash"].as_str()?.to_owned()))).collect())
        .unwrap_or_default();
    Ok(Kind::Index { objects: objects.to_owned(), map })
}

/// Content of a file of an archive, whatever its checksum: the game never compares it, and some servers falsify
/// those of their pack so that other programs refuse it.
pub(crate) fn read_entry<R: Read>(mut file: zip::read::ZipFile<'_, R>) -> Option<Vec<u8>> {
    let size = file.size();
    let mut out = Vec::with_capacity(size.min(1 << 24) as usize);
    // The checksum is compared after the last byte.
    (file.read_to_end(&mut out).is_ok() || out.len() as u64 == size).then_some(out)
}

fn raw_read(kind: &Kind, path: &str) -> Option<Vec<u8>> {
    match kind {
        Kind::Zip(z) => {
            let mut z = z.clone();
            read_entry(z.by_name(path).ok()?)
        }
        Kind::Dir(root) => std::fs::read(file_in(root, path)?).ok(),
        Kind::Index { objects, map } => {
            let h = map.get(path)?;
            std::fs::read(objects.join(h.get(..2)?).join(h)).ok()
        }
    }
}

fn raw_contains(kind: &Kind, path: &str) -> bool {
    match kind {
        Kind::Zip(z) => z.index_for_name(path).is_some(),
        Kind::Dir(root) => file_in(root, path).is_some_and(|file| file.is_file()),
        Kind::Index { map, .. } => map.contains_key(path),
    }
}

/// File of an unpacked pack behind a resource path; none if a segment could leave the folder.
/// The paths are built from identifiers written in the pack's own files (`ns:../../x`), and a
/// zip, which looks a path up by its exact name, never leaves the pack either.
fn file_in(root: &Path, path: &str) -> Option<PathBuf> {
    let refused = |segment: &str| matches!(segment, "" | "." | "..") || segment.contains(['\\', ':']);
    (!path.split('/').any(refused)).then(|| root.join(path))
}

/// Overlays and filter of an opened pack; meta absent or unreadable: none.
fn pack_layers(kind: &Kind) -> PackLayers {
    let Some(meta) = raw_read(kind, "pack.mcmeta").and_then(|b| crate::packs::meta_json(&b)) else {
        return PackLayers::default();
    };
    let overlays = crate::packs::overlays(&meta).unwrap_or_default().into_iter().map(|d| format!("{d}/")).collect();
    PackLayers { overlays, filter: crate::packs::filter(&meta) }
}

impl Source {
    fn ready(name: String, spec: Spec, kind: Kind) -> Self {
        let cell = std::sync::OnceLock::new();
        let _ = cell.set(Some(Opened { kind, layers: PackLayers::default() }));
        Source { name, spec, pack: false, kind: cell }
    }

    /// Marks the source as a resource pack: overlays and filter of its `pack.mcmeta`.
    pub fn as_pack(mut self) -> Self {
        self.pack = true;
        if let Some(Some(o)) = self.kind.get_mut() {
            o.layers = pack_layers(&o.kind);
        }
        self
    }

    pub fn zip(path: &Path) -> Result<Self> {
        Ok(Source::ready(path.display().to_string(), Spec::Zip(path.to_owned()), open_zip(path)?))
    }

    pub fn dir(path: &Path) -> Self {
        Source::ready(path.display().to_string(), Spec::Dir(path.to_owned()), Kind::Dir(path.to_owned()))
    }

    /// Asset index (`assets/indexes/<id>.json`) and its `objects` folder.
    pub fn index(index: &Path, objects: &Path) -> Result<Self> {
        let spec = Spec::Index(index.to_owned(), objects.to_owned());
        Ok(Source::ready(index.display().to_string(), spec, open_index(index, objects)?))
    }

    /// Source opened only at first access (pack or jar when the cache serves the rest).
    pub fn lazy(path: &Path, index_objects: Option<&Path>) -> Self {
        let spec = match index_objects {
            Some(o) => Spec::Index(path.to_owned(), o.to_owned()),
            None if path.is_dir() => Spec::Dir(path.to_owned()),
            None => Spec::Zip(path.to_owned()),
        };
        Source { name: path.display().to_string(), spec, pack: false, kind: std::sync::OnceLock::new() }
    }

    fn opened(&self) -> Option<&Opened> {
        self.kind
            .get_or_init(|| {
                let k = match &self.spec {
                    Spec::Zip(p) => open_zip(p),
                    Spec::Dir(p) => Ok(Kind::Dir(p.clone())),
                    Spec::Index(i, o) => open_index(i, o),
                };
                let kind = k.map_err(|e| eprintln!("resources: {e}")).ok()?;
                let layers = if self.pack { pack_layers(&kind) } else { PackLayers::default() };
                Some(Opened { kind, layers })
            })
            .as_ref()
    }

    /// A resource pack (player, server, world), not the game's own files.
    pub fn is_pack(&self) -> bool {
        self.pack
    }

    /// Folder or archive this source reads.
    pub fn path(&self) -> &Path {
        match &self.spec {
            Spec::Zip(p) | Spec::Dir(p) | Spec::Index(p, _) => p,
        }
    }

    /// A namespace of this source has one of these `folders` (`shaders`, ...), overlays included. Reads the
    /// list of an archive; an unpacked pack is not walked through.
    pub fn has_folder(&self, folders: &[&str]) -> bool {
        let Some(o) = self.opened() else { return false };
        let Kind::Dir(root) = &o.kind else {
            return folders.iter().any(|folder| !self.list(&format!("assets/*/{folder}/"), "").is_empty());
        };
        o.layers.overlays.iter().map(String::as_str).chain([""]).any(|overlay| {
            let namespaces = std::fs::read_dir(root.join(overlay).join("assets")).into_iter().flatten().flatten();
            namespaces.map(|ns| ns.path()).any(|ns| folders.iter().any(|folder| ns.join(folder).is_dir()))
        })
    }

    /// The filter of this pack hides `path` in the lower packs.
    pub fn hides(&self, path: &str) -> bool {
        self.pack && self.opened().and_then(|o| o.layers.filter.as_ref()).is_some_and(|f| f.hides_file(path))
    }

    pub fn has_filter(&self) -> bool {
        self.pack && self.opened().is_some_and(|o| o.layers.filter.is_some())
    }

    /// Presence of `path` (overlays included) without reading it.
    fn contains(&self, path: &str) -> bool {
        let Some(o) = self.opened() else { return false };
        o.layers.overlays.iter().any(|d| raw_contains(&o.kind, &format!("{d}{path}"))) || raw_contains(&o.kind, path)
    }

    fn tag(&self) -> &'static str {
        match self.spec {
            Spec::Zip(_) => "zip",
            Spec::Dir(_) => "directory",
            Spec::Index(..) => "index",
        }
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let got = self.read_inner(path);
        let found = if got.is_some() { "found" } else { "absent" };
        crate::cache::trace(format_args!("read {} {path}: {found} ({})", self.tag(), self.name));
        got
    }

    /// Read: applicable overlays first (the last declared wins), then the root.
    fn read_inner(&self, path: &str) -> Option<Vec<u8>> {
        let o = self.opened()?;
        o.layers
            .overlays
            .iter()
            .find_map(|d| raw_read(&o.kind, &format!("{d}{path}")))
            .or_else(|| raw_read(&o.kind, path))
    }

    /// Paths of the root and the overlays (overlay prefix removed), duplicates possible.
    pub fn list(&self, prefix: &str, suffix: &str) -> Vec<String> {
        crate::cache::trace(format_args!("list {} {prefix}*{suffix} ({})", self.tag(), self.name));
        let Some(o) = self.opened() else { return Vec::new() };
        let overlays = &o.layers.overlays;
        let keep = |n: &str| -> Option<String> {
            let n = overlays.iter().find_map(|d| n.strip_prefix(d.as_str())).unwrap_or(n);
            (has_prefix(n, prefix) && n.ends_with(suffix)).then(|| n.to_owned())
        };
        match &o.kind {
            Kind::Zip(z) => z.file_names().filter_map(|n| keep(&n.ok()?)).collect(),
            Kind::Dir(root) => {
                let mut out = Vec::new();
                walk(root, &mut out);
                out.iter().filter_map(|n| keep(n)).collect()
            }
            Kind::Index { map, .. } => map.keys().filter_map(|n| keep(n)).collect(),
        }
    }
}

/// `path` starts with `prefix`, where a `*` stands for one whole path segment: `assets/*/font/`
/// lists a folder in every namespace.
fn has_prefix(path: &str, prefix: &str) -> bool {
    let Some((head, tail)) = prefix.split_once('*') else { return path.starts_with(prefix) };
    path.strip_prefix(head)
        .and_then(|rest| rest.find('/').map(|slash| &rest[slash..]))
        .is_some_and(|after_segment| after_segment.starts_with(tail))
}

fn walk(root: &Path, out: &mut Vec<String>) {
    walk_files(root, &mut |p| {
        if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    });
}

/// Files under `top`, in directory order. A symbolic link is followed (what is read through it is
/// found), under each of its names if several lead to the same folder. Only a link back to a
/// folder being walked, or above one, is left out: the walk cannot loop.
pub(crate) fn walk_files(top: &Path, f: &mut dyn FnMut(&Path)) {
    walk_files_in(top, &mut Vec::new(), f);
}

/// `through`: folders (resolved) that hold the links followed down to `dir`.
fn walk_files_in(dir: &Path, through: &mut Vec<PathBuf>, f: &mut dyn FnMut(&Path)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let p = e.path();
        if kind.is_symlink() && p.is_dir() {
            let (Ok(target), Ok(here)) = (std::fs::canonicalize(&p), std::fs::canonicalize(dir)) else { continue };
            // An endless descent would come back to a target already on the way: the link followed
            // next inside that target is held by a folder under it, on this stack.
            through.push(here);
            if !through.iter().any(|held| held.starts_with(&target)) {
                walk_files_in(&p, through, f);
            }
            through.pop();
        } else if kind.is_dir() {
            walk_files_in(&p, through, f);
        } else {
            f(&p);
        }
    }
}

/// Stack of sources: the first has priority. In front of it, possibly, the resource
/// cache (`cache.rs`), which is authoritative for the paths and listings it knows (absences
/// included); the rest falls through to the stack (sounds, or a resource the cache forgot).
pub struct Assets {
    /// Stack and recording, shared with the baking views.
    shared: Arc<Shared>,
    store: Option<Arc<crate::cache::Store>>,
    /// Baking view of a section (`cooking_view`): its reads never go into
    /// the snapshot, those of the other views and the other threads keep going there.
    unrecorded: bool,
}

struct Shared {
    sources: Vec<Source>,
    /// Cold launch: reads to put in the cache snapshot.
    recorder: std::sync::Mutex<Option<crate::cache::Recorder>>,
    /// Recording suspended for everyone (old path, `RUSTCRAFT_OPT_RECORDLOCAL=0`).
    paused: std::sync::atomic::AtomicUsize,
}

/// Suspends recording as long as it lives.
pub struct Pause<'a>(&'a std::sync::atomic::AtomicUsize);

impl Drop for Pause<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Prefix of the stack keys in the snapshot (never a pack path: they start with
/// `assets/`); value: each file framed by its length (u32 LE), top pack first.
const STACK: &str = "pile:";

/// Snapshot key of [`Assets::read_all`] for `path`: a file read later through it is put in the
/// snapshot by passing this key to the cache's end of startup.
pub fn stacked_read_key(path: &str) -> String {
    format!("{STACK}{path}")
}

fn frame(files: &[Vec<u8>]) -> Option<Vec<u8>> {
    if files.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(files.iter().map(|f| f.len() + 4).sum());
    for f in files {
        out.extend_from_slice(&(f.len() as u32).to_le_bytes());
        out.extend_from_slice(f);
    }
    Some(out)
}

fn unframe(mut b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while let Some((len, rest)) = b.split_first_chunk::<4>() {
        let n = u32::from_le_bytes(*len) as usize;
        let Some((f, rest)) = rest.split_at_checked(n) else { break };
        out.push(f.to_vec());
        b = rest;
    }
    out
}

/// Files never put in the snapshot (sounds: read on demand in the index).
fn unrecorded(path: &str) -> bool {
    path.ends_with(".ogg")
}

impl Assets {
    pub fn new(sources: Vec<Source>) -> Self {
        let shared =
            Shared { sources, recorder: std::sync::Mutex::new(None), paused: std::sync::atomic::AtomicUsize::new(0) };
        Assets { shared: Arc::new(shared), store: None, unrecorded: false }
    }

    /// Same stack and same cache, reads never recorded (baking of a section, whose
    /// result is cached). The other views and the other threads always record.
    pub fn cooking_view(&self) -> Assets {
        Assets { shared: self.shared.clone(), store: self.store.clone(), unrecorded: true }
    }

    /// Same stack, all sources opened at first access only.
    pub fn lazy(client_jar: &Path, packs: &[PathBuf], index: Option<(&Path, &Path)>) -> Self {
        let mut sources: Vec<Source> = packs.iter().map(|p| Source::lazy(p, None).as_pack()).collect();
        if let Some((i, o)) = index {
            sources.push(Source::lazy(i, Some(o)));
        }
        sources.push(Source::lazy(client_jar, None));
        Assets::new(sources)
    }

    /// Puts the resource cache in front of the stack.
    pub fn with_store(mut self, store: Arc<crate::cache::Store>) -> Self {
        self.store = Some(store);
        self
    }

    /// Starts recording the reads (cold launch).
    pub fn start_recording(&self) {
        if let Ok(mut r) = self.shared.recorder.lock() {
            *r = Some(crate::cache::Recorder::default());
        }
    }

    /// Old path: suspends recording for all threads as long as it lives.
    pub fn pause_recording(&self) -> Pause<'_> {
        self.shared.paused.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Pause(&self.shared.paused)
    }

    pub(crate) fn take_recording(&self) -> Option<crate::cache::Recorder> {
        self.shared.recorder.lock().ok()?.take()
    }

    fn record(&self, f: impl FnOnce(&mut crate::cache::Recorder)) {
        if self.unrecorded || self.shared.paused.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            return;
        }
        if let Ok(mut r) = self.shared.recorder.lock()
            && let Some(r) = r.as_mut()
        {
            f(r);
        }
    }

    pub(crate) fn stack_list(&self, prefix: &str, suffix: &str) -> Vec<String> {
        if !self.shared.sources.iter().any(Source::has_filter) {
            let mut all: Vec<String> = self.shared.sources.iter().flat_map(|s| s.list(prefix, suffix)).collect();
            all.sort_unstable();
            all.dedup();
            return all;
        }
        // From bottom to top: a pack's filter removes what the lower packs listed.
        let mut all = std::collections::BTreeSet::new();
        for s in self.shared.sources.iter().rev() {
            if s.has_filter() {
                all.retain(|p: &String| !s.hides(p));
            }
            all.extend(s.list(prefix, suffix));
        }
        all.into_iter().collect()
    }

    /// Rank (0 = top) of the pack that provides `path`; `None`: absent or hidden by a filter.
    fn rank_of(&self, path: &str) -> Option<usize> {
        for (i, s) in self.shared.sources.iter().enumerate() {
            if s.contains(path) {
                return Some(i);
            }
            if s.hides(path) {
                return None;
            }
        }
        None
    }

    /// True if a pack provides `path`, which is not read.
    pub(crate) fn has(&self, path: &str) -> bool {
        let known = self.store.as_ref().and_then(|s| s.knows(path));
        known.unwrap_or_else(|| self.rank_of(path).is_some())
    }

    /// First pack that has `path` among `sources` (top to bottom), stopping at the filter.
    fn first_of(sources: &[Source], path: &str) -> Option<Vec<u8>> {
        for s in sources {
            if let Some(b) = s.read(path) {
                return Some(b);
            }
            if s.hides(path) {
                return None;
            }
        }
        None
    }

    /// File of the topmost pack. Metadata `<resource>.mcmeta`: only from the pack of the
    /// resource or a pack above it (a texture replaced by a pack without `.mcmeta` does not keep
    /// the animation of a lower pack); without a base resource, first found.
    pub(crate) fn stack_read(&self, path: &str) -> Option<Vec<u8>> {
        if let Some(base) = path.strip_suffix(".mcmeta")
            && let Some(rank) = self.rank_of(base)
        {
            return Self::first_of(&self.shared.sources[..=rank], path);
        }
        Self::first_of(&self.shared.sources, path)
    }

    /// The file of each pack that has it, top to bottom, stopping at the first pack whose filter
    /// hides it (included).
    pub(crate) fn stack_read_all(&self, path: &str) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for s in &self.shared.sources {
            out.extend(s.read(path));
            if s.hides(path) {
                break;
            }
        }
        out
    }

    /// Read of a snapshot key: simple path, or framed stack ([`STACK`]).
    pub(crate) fn stack_read_key(&self, key: &str) -> Option<Vec<u8>> {
        match key.strip_prefix(STACK) {
            Some(path) => frame(&self.stack_read_all(path)),
            None => self.stack_read(key),
        }
    }

    /// Like [`Assets::read`], the file of each pack that has it (top pack first):
    /// stacked definitions (fonts, blockstates, sound indexes, languages).
    pub fn read_all(&self, path: &str) -> Vec<Vec<u8>> {
        self.read(&stacked_read_key(path)).map(|b| unframe(&b)).unwrap_or_default()
    }

    /// Decoded image (RGBA) of a PNG; taken from the cache without decoding when it knows it.
    pub fn image(&self, path: &str) -> Option<crate::texture::Image> {
        use crate::cache::Hit;
        if let Some(s) = &self.store {
            match s.image(path) {
                Hit::Found(i) => return Some(i),
                Hit::Absent => return None,
                Hit::Unknown => crate::cache::trace(format_args!("cache: unknown image {path}")),
            }
        }
        let img = self.stack_read(path).and_then(|b| crate::texture::Image::decode_png(&b));
        if !unrecorded(path) {
            self.record(|r| {
                let v = img.clone().map_or(crate::cache::Snap::Absent, crate::cache::Snap::Image);
                r.files.insert(path.to_owned(), v);
            });
        }
        img
    }

    /// Client jar of the installed version, plus the given packs (decreasing priority).
    /// `index`: launcher asset index and its objects folder (Unicode fonts, languages, sounds),
    /// placed before the jar like in the game; ignored if unreadable.
    pub fn for_install(client_jar: &Path, packs: &[PathBuf], index: Option<(&Path, &Path)>) -> Result<Self> {
        let mut sources = Vec::new();
        for p in packs {
            sources.push(if p.is_dir() { Source::dir(p) } else { Source::zip(p)? }.as_pack());
        }
        if let Some(src) = index.and_then(|(i, o)| Source::index(i, o).ok()) {
            sources.push(src);
        }
        sources.push(Source::zip(client_jar)?);
        Ok(Assets::new(sources))
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        use crate::cache::Hit;
        if let Some(s) = &self.store {
            match s.read(path) {
                Hit::Found(b) => return Some(b),
                Hit::Absent => return None,
                Hit::Unknown if unrecorded(path) => {}
                Hit::Unknown => crate::cache::trace(format_args!("cache: unknown file {path}")),
            }
        }
        let got = self.stack_read_key(path);
        if !unrecorded(path) {
            self.record(|r| {
                let v = got.clone().map_or(crate::cache::Snap::Absent, crate::cache::Snap::Raw);
                r.files.insert(path.to_owned(), v);
            });
        }
        got
    }

    /// Paths present in at least one source, without duplicates. A `*` in `prefix` stands for one
    /// path segment (`assets/*/lang/`: the folder in every namespace).
    pub fn list(&self, prefix: &str, suffix: &str) -> Vec<String> {
        if let Some(l) = self.store.as_ref().and_then(|s| s.list(prefix, suffix)) {
            return l;
        }
        let all = self.stack_list(prefix, suffix);
        self.record(|r| {
            r.lists.insert((prefix.to_owned(), suffix.to_owned()), all.clone());
        });
        all
    }

    /// The stack itself, top first: reads straight from it are neither recorded nor served by the cache.
    pub fn sources(&self) -> &[Source] {
        &self.shared.sources
    }

    pub fn source_names(&self) -> impl Iterator<Item = &str> {
        self.shared.sources.iter().map(|s| s.name.as_str())
    }
}

/// `minecraft:block/stone` → (`minecraft`, `block/stone`); without namespace → `minecraft`.
pub fn split_id(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("minecraft", id))
}

/// Identifier read like the game, as `<namespace>:<path>`; `None` if it is not one.
pub fn read_id(v: Option<&serde_json::Value>) -> Option<String> {
    parse_id(v?.as_str()?)
}

/// Same as [`read_id`], from a text.
pub fn parse_id(id: &str) -> Option<String> {
    if !crate::font::valid_id(id) {
        return None;
    }
    let (ns, path) = split_id(id);
    Some(format!("{}:{path}", if ns.is_empty() { "minecraft" } else { ns }))
}

/// Integer read like the game: truncated number, never a boolean. Too large, only its 32 low bits stay:
/// the colour `4294967295` is -1.
pub fn read_int(v: &serde_json::Value) -> Option<i32> {
    let n = v.as_number()?;
    n.as_i128().or_else(|| n.as_f64().map(|x| x as i128)).map(|n| n as i32)
}

/// Test packs written in the temporary folder (the worktree's under the build queue).
#[cfg(test)]
pub(crate) mod testkit {
    use std::path::PathBuf;

    pub(crate) fn dir(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-assets-{name}-{}", std::process::id())));
        for (p, b) in files {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().expect("parent")).expect("directory");
            std::fs::write(f, b).expect("write");
        }
        std::fs::create_dir_all(&root).expect("directory");
        root
    }

    /// Stack: packs (top to bottom) above a base that plays the jar.
    pub(crate) fn stack(packs: &[&PathBuf], base: &std::path::Path) -> super::Assets {
        let mut s: Vec<super::Source> = packs.iter().map(|p| super::Source::dir(p).as_pack()).collect();
        s.push(super::Source::dir(base));
        super::Assets::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{dir, stack};
    use super::*;

    const PNG: &str = "assets/minecraft/textures/block/x.png";
    const META: &str = "assets/minecraft/textures/block/x.png.mcmeta";

    /// Symbolic links in an unpacked pack: two to the same folder outside give its files under
    /// both names; one back to the pack, one to its own parent folder and two folders that link
    /// to each other are not looped through (the walk used to descend until the system refused
    /// the path).
    #[test]
    fn walk_follows_links_without_looping() {
        let root = dir("walk-links", &[("f.txt", b"f"), ("sub/g.txt", b"g")]);
        let outside = dir("walk-links-outside", &[("h.txt", b"h")]);
        let pair = dir("walk-links-pair", &[("one/i.txt", b"i"), ("two/j.txt", b"j")]);
        // Windows without the right to make symbolic links: a junction (a link for the walk too).
        #[cfg(windows)]
        let link = |target: &Path, at: &Path| {
            std::os::windows::fs::symlink_dir(target, at).is_ok()
                || std::process::Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(at)
                    .arg(target)
                    .output()
                    .is_ok_and(|o| o.status.success())
        };
        #[cfg(unix)]
        let link = |target: &Path, at: &Path| std::os::unix::fs::symlink(target, at).is_ok();
        let made = link(&root, &root.join("loop"))
            && link(&root.join("sub"), &root.join("sub").join("up"))
            && link(&outside, &root.join("linked"))
            && link(&outside, &root.join("same"))
            && link(&pair.join("two"), &pair.join("one").join("to-two"))
            && link(&pair.join("one"), &pair.join("two").join("to-one"))
            && link(&pair.join("one"), &root.join("pair"));
        if !made {
            eprintln!("walk_follows_links_without_looping: symbolic links cannot be created here, skipped");
            return;
        }
        let mut out = Vec::new();
        walk(&root, &mut out);
        out.sort();
        assert_eq!(out, ["f.txt", "linked/h.txt", "pair/i.txt", "pair/to-two/j.txt", "same/h.txt", "sub/g.txt"]);
        // The cache key lists the folder through the same walk.
        let mut key = String::new();
        crate::cache::identity(&root, &mut key);
        assert!(key.lines().next().is_some_and(|l| l.ends_with("|folder 6")), "{key}");
    }

    #[test]
    fn metadata_never_comes_from_below_the_resource() {
        let base = dir("meta-base", &[(PNG, b"base"), (META, b"anim")]);
        // The pack replaces the image without meta: the animation of the base does not apply.
        let pack = dir("meta-pack", &[(PNG, b"fixed")]);
        let a = stack(&[&pack], &base);
        assert_eq!(a.read(PNG).as_deref(), Some(&b"fixed"[..]));
        assert_eq!(a.read(META), None);
        // Meta alone in a pack above the image: it applies.
        let only_meta = dir("meta-only", &[(META, b"top")]);
        let a = stack(&[&only_meta], &base);
        assert_eq!(a.read(META).as_deref(), Some(&b"top"[..]));
        // File without a base resource (pack meta): first found.
        let b2 = dir("meta-root", &[("assets/pack.mcmeta", b"lang")]);
        assert_eq!(stack(&[&pack], &b2).read("assets/pack.mcmeta").as_deref(), Some(&b"lang"[..]));
    }

    #[test]
    fn stacked_reads_top_first() {
        let base = dir("all-base", &[("assets/minecraft/font/default.json", b"bottom")]);
        let mid = dir("all-mid", &[("assets/minecraft/font/other.json", b"x")]);
        let top = dir("all-top", &[("assets/minecraft/font/default.json", b"top")]);
        let a = stack(&[&top, &mid], &base);
        assert_eq!(a.read_all("assets/minecraft/font/default.json"), vec![b"top".to_vec(), b"bottom".to_vec()]);
        assert!(a.read_all("assets/minecraft/font/absent.json").is_empty());
        let framed = frame(&[b"a".to_vec(), Vec::new(), b"bcd".to_vec()]).expect("stack");
        assert_eq!(unframe(&framed), vec![b"a".to_vec(), Vec::new(), b"bcd".to_vec()]);
        assert_eq!(frame(&[]), None);
    }

    /// An identifier of an unpacked pack cannot name a file outside its folder, whichever way its
    /// path climbs; the same file is read by its plain path.
    #[test]
    fn an_unpacked_pack_never_reads_outside_its_folder() {
        let parent = dir("confined", &[("outside.png", b"outside"), ("pack/assets/ns/textures/inside.png", b"inside")]);
        let a = Assets::new(vec![Source::dir(&parent.join("pack")).as_pack()]);
        assert_eq!(a.read("assets/ns/textures/inside.png").as_deref(), Some(&b"inside"[..]));
        let absolute = parent.join("outside.png").to_string_lossy().replace('\\', "/");
        for path in [
            "assets/ns/textures/../../../../outside.png",
            "assets/ns/textures/..\\..\\..\\..\\outside.png",
            "assets/ns/textures/./inside.png",
            "assets/ns/textures//inside.png",
            absolute.as_str(),
        ] {
            assert_eq!(a.read(path), None, "{path}");
            assert_eq!(a.rank_of(path), None, "{path}");
        }
    }

    /// A `*` in the listed prefix matches one namespace: fonts and languages of every namespace,
    /// nested folders kept, other folders and deeper `*` positions not matched.
    #[test]
    fn listing_with_a_namespace_wildcard() {
        let base = dir(
            "wild-base",
            &[
                ("assets/minecraft/font/default.json", b"d"),
                ("assets/minecraft/font/include/space.json", b"s"),
                ("assets/minecraft/models/font/x.json", b"m"),
            ],
        );
        let pack = dir("wild-pack", &[("assets/pack/font/icons.json", b"i"), ("assets/pack/lang/en_us.json", b"l")]);
        let a = stack(&[&pack], &base);
        let fonts = a.list("assets/*/font/", ".json");
        let want = [
            "assets/minecraft/font/default.json",
            "assets/minecraft/font/include/space.json",
            "assets/pack/font/icons.json",
        ];
        assert_eq!(fonts, want);
        assert_eq!(a.list("assets/*/lang/", ".json"), ["assets/pack/lang/en_us.json"]);
        assert!(has_prefix("assets/a/font/x", "assets/*/font/"));
        assert!(!has_prefix("assets/font/x", "assets/*/font/"), "no namespace segment");
        assert!(!has_prefix("assets/a/b/font/x", "assets/*/font/"), "two segments");
    }

    #[test]
    fn overlays_win_over_the_pack_root_in_declared_order() {
        let meta = br#"{"pack":{"description":"t","min_format":97,"max_format":97},
            "overlays":{"entries":[
                {"directory":"ov_a","min_format":97,"max_format":98},
                {"directory":"ov_b","min_format":[97,1],"max_format":97},
                {"directory":"ov_old","formats":[40,50]}]}}"#;
        // `ov_old` targets old versions: all the entries must then have `formats`.
        assert_eq!(crate::packs::overlays(&crate::packs::meta_json(meta).expect("json")), None);
        let meta = br#"{"pack":{"description":"t","min_format":97,"max_format":97},
            "overlays":{"entries":[
                {"directory":"ov_a","min_format":97,"max_format":98},
                {"directory":"ov_b","min_format":[97,1],"max_format":97},
                {"directory":"ov_c","min_format":[97,2],"max_format":99}]}}"#;
        let base = dir("ov-base", &[(PNG, b"base")]);
        let pack = dir(
            "ov-pack",
            &[
                ("pack.mcmeta", meta),
                (PNG, b"root"),
                ("ov_a/assets/minecraft/textures/block/x.png", b"a"),
                ("ov_a/assets/minecraft/textures/block/y.png", b"y"),
                ("ov_b/assets/minecraft/textures/block/x.png", b"b"),
                ("ov_c/assets/minecraft/textures/block/x.png", b"c"),
            ],
        );
        let a = stack(&[&pack], &base);
        // ov_c does not target 97.1; ov_b, declared after ov_a, wins.
        assert_eq!(a.read(PNG).as_deref(), Some(&b"b"[..]));
        assert_eq!(a.read("assets/minecraft/textures/block/y.png").as_deref(), Some(&b"y"[..]));
        let l = a.list("assets/minecraft/textures/block/", ".png");
        assert_eq!(l, ["assets/minecraft/textures/block/x.png", "assets/minecraft/textures/block/y.png"]);
    }

    #[test]
    fn filter_hides_lower_packs_only() {
        let base = dir(
            "flt-base",
            &[(PNG, b"base"), ("assets/minecraft/textures/block/z.png", b"z"), ("assets/other/textures/block/x.png", b"o")],
        );
        let meta = br#"{"pack":{"description":"t","min_format":97,"max_format":97},
            "filter":{"block":[{"namespace":"minecraft","path":"block/x"}]}}"#;
        let pack = dir("flt-pack", &[("pack.mcmeta", meta)]);
        let mine = dir("flt-mine", &[("pack.mcmeta", meta), (PNG, b"mine")]);
        let a = stack(&[&pack], &base);
        assert_eq!(a.read(PNG), None);
        assert!(a.read("assets/minecraft/textures/block/z.png").is_some());
        // Namespace not targeted: nothing hidden.
        assert!(a.read("assets/other/textures/block/x.png").is_some());
        assert_eq!(a.list("assets/minecraft/textures/block/", ".png"), ["assets/minecraft/textures/block/z.png"]);
        // The content of the filtering pack stays visible, and the stack stops at it.
        let a = stack(&[&mine], &base);
        assert_eq!(a.read(PNG).as_deref(), Some(&b"mine"[..]));
        assert_eq!(a.read_all(PNG), vec![b"mine".to_vec()]);
        // Invalid pattern: section ignored.
        let bad = dir(
            "flt-bad",
            &[("pack.mcmeta", br#"{"pack":{"description":"t"},"filter":{"block":[{"path":"("}]}}"#)],
        );
        assert!(stack(&[&bad], &base).read(PNG).is_some());
    }
}
