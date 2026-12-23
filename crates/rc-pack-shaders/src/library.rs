//! The shader compiler the launcher installs with the game: found, checked, taken out of its archive.
//! Nothing is ever downloaded.

use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, OS};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rc_data::Install;
use sha1::{Digest, Sha1};

/// The library, as a file of `dir`. Its content is compared every time with the archive of the game, itself checked
/// against the launcher's list: a damaged or changed copy is written again.
pub(crate) fn extract(install: &Install, dir: &Path) -> Result<PathBuf, String> {
    let file = format!("{DLL_PREFIX}shaderc{DLL_SUFFIX}");
    let processor = match ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    let inside = format!("{OS}/{processor}/org/lwjgl/shaderc/{file}");
    let mut why = format!("nothing for this system in the launcher's list of {}", install.version);
    for (archive, sha1) in install.library("lwjgl-shaderc") {
        let library = match checked(&archive, &sha1).and_then(|bytes| unzip(bytes, &inside)) {
            Ok(Some(library)) => library,
            // Java classes, or another processor.
            Ok(None) => continue,
            Err(e) => {
                why = format!("{}: {e}", archive.display());
                continue;
            }
        };
        let path = std::path::absolute(dir.join(&file)).map_err(|e| e.to_string())?;
        return write(&path, &library).map(|()| path).map_err(|e| format!("{}: {e}", dir.display()));
    }
    Err(why)
}

fn checked(archive: &Path, sha1: &str) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(archive).map_err(|e| e.to_string())?;
    let found: String = Sha1::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if found == sha1 { Ok(bytes) } else { Err(format!("fingerprint {found} instead of {sha1}")) }
}

/// `None`: no such file in the archive.
fn unzip(archive: Vec<u8>, name: &str) -> Result<Option<Vec<u8>>, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|e| e.to_string())?;
    let Some(index) = zip.index_for_name(name) else { return Ok(None) };
    rc_data::pack_zip::read_entry(&mut zip, index).map(Some).ok_or_else(|| format!("{name} unreadable"))
}

/// Under a name of its own first: another client may read `path` meanwhile, or hold it loaded (then its content is
/// already the right one).
fn write(path: &Path, content: &[u8]) -> std::io::Result<()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let there = || std::fs::read(path).is_ok_and(|old| old == content);
    if there() {
        return Ok(());
    }
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path).or_else(|e| {
        let _ = std::fs::remove_file(&tmp);
        if there() { Ok(()) } else { Err(e) }
    })
}
