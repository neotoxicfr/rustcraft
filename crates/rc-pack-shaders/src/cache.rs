//! Programs compiled for our cards, kept from one start to the next: the compiler takes most of the time.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use sha1::{Digest, Sha1};

use crate::{Program, Sources, include};

/// To change with anything that changes the output of the compiler for the same texts.
const FORMAT: u32 = 1;

/// Someone who writes a pack leaves a file per change: above the first size, the oldest files go until the second one.
const FULL: u64 = 64 << 20;
const TRIMMED: u64 = 32 << 20;

/// Name of the file of a program: everything it is made of. An include under a condition counts even if it is not used.
pub(crate) fn key(
    program: &Program,
    defines: &[(String, Option<String>)],
    additions: &str,
    sources: &Sources,
) -> String {
    let text = sources.programs.get(program);
    let mut hash = Sha1::new();
    hash.update(format!("{FORMAT} {:?} {defines:?} {additions:?} {text:?}", program.stage));
    let mut left = text.map(|text| include::includes(text)).unwrap_or_default();
    let mut seen = BTreeSet::new();
    while let Some(id) = left.pop() {
        if seen.contains(&id) {
            continue;
        }
        let text = sources.includes.get(&id);
        hash.update(format!("{id:?} {text:?}"));
        left.extend(text.map(|text| include::includes(text)).unwrap_or_default());
        seen.insert(id);
    }
    hex(&hash.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Content of the file, if it is still what was written: its fingerprint comes first.
pub(crate) fn read(dir: &Path, key: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(dir.join(key)).ok()?;
    let (fingerprint, content) = bytes.split_at_checked(20)?;
    (Sha1::digest(content)[..] == *fingerprint).then(|| content.to_vec())
}

/// A failure only costs time at the next start.
pub(crate) fn write(dir: &Path, key: &str, content: &[u8]) {
    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    // Another client may write the same file.
    let tmp = dir.join(format!("{}-{}.tmp", std::process::id(), WRITTEN.fetch_add(1, Ordering::Relaxed)));
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&tmp, [&Sha1::digest(content)[..], content].concat()))
        .and_then(|()| std::fs::rename(&tmp, dir.join(key)));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
}

pub(crate) fn trim(dir: &Path) {
    trim_to(dir, FULL, TRIMMED);
}

pub(crate) fn trim_to(dir: &Path, full: u64, trimmed: u64) {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<_> = files
        .filter_map(|file| {
            let data = file.metadata().ok()?;
            Some((data.modified().unwrap_or(SystemTime::UNIX_EPOCH), data.len(), file.path()))
        })
        .collect();
    let mut size: u64 = files.iter().map(|(_, len, _)| len).sum();
    if size <= full {
        return;
    }
    files.sort();
    for (_, len, path) in files {
        if size <= trimmed {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            size -= len;
        }
    }
}
