//! What the player's installation is asked only when it is needed, never by the ordinary
//! preparation: one program of `tools/extractor`, a few seconds, once per version. The answer stays
//! in the cache under a fingerprint of its own: changing the program does not rebuild `data.bin`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use crate::prepare::{absolute, cache_root, client_classpath, fnv_sources, locate, run_java, server_classpath};
use crate::{Error, Result};

const TABLES: &str = "datafix_tables";
const TABLES_EXTRACTOR_SRC: &str = include_str!("../../../tools/extractor/datafix_tables/DatafixTablesExtractor.java");

/// The long tables the conversion of the oldest worlds (before 1.13) reads, taken out of an
/// installed version by `DatafixTablesExtractor.java` (an NBT file) and decoded by `read`: from the
/// cache, otherwise by asking the game. What `read` refuses in the cache is asked again.
pub fn datafix_tables<T, E: std::fmt::Display>(
    version: &str,
    read: impl Fn(&[u8]) -> std::result::Result<T, E>,
) -> Result<T> {
    let dir = cache_root().join(version);
    let read = |body: &[u8]| read(body).map_err(|e| Error::Format(format!("{TABLES}: {e}")));
    load_or_extract(&dir, TABLES, &[version, TABLES_EXTRACTOR_SRC], read, || {
        let install = locate(version)?;
        let java = install.java.as_deref().ok_or_else(|| Error::Missing("launcher's Java not found".into()))?;
        // An incomplete game: the classes are also in the server jar the preparation then fetched.
        let cp = client_classpath(&install)
            .or_else(|| server_classpath(&dir, version).ok())
            .ok_or_else(|| Error::Missing(format!("version {version}: files of the game missing")))?;
        extract(java, &cp, &dir, TABLES, TABLES_EXTRACTOR_SRC)
    })
}

/// `<name>.bin` of the cache folder `dir`: fingerprint of the `sources` (the version and the
/// program), then what the program wrote, decoded by `decode`.
pub(crate) fn load_or_extract<T>(
    dir: &Path,
    name: &str,
    sources: &[&str],
    decode: impl Fn(&[u8]) -> Result<T>,
    extract: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<T> {
    // Several callers at once: the first one extracts, the others read its file.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let path = dir.join(format!("{name}.bin"));
    let fingerprint = fnv_sources(sources).to_le_bytes();
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(body) = bytes.strip_prefix(&fingerprint)
        && let Ok(answer) = decode(body)
    {
        return Ok(answer);
    }
    let body = extract()?;
    let answer = decode(&body)?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let tmp = dir.join(format!("{name}-{}.tmp", std::process::id()));
    std::fs::write(&tmp, [&fingerprint[..], &body].concat()).map_err(|e| Error::io(&tmp, e))?;
    std::fs::rename(&tmp, &path).map_err(|e| Error::io(&path, e))?;
    Ok(answer)
}

/// Runs the program `source` in a folder of `dir` of its own (two clients may do it at once),
/// removed afterwards; the bytes it wrote.
pub(crate) fn extract(java: &Path, classpath: &[PathBuf], dir: &Path, name: &str, source: &str) -> Result<Vec<u8>> {
    let cp = std::env::join_paths(classpath).map_err(|e| Error::Format(e.to_string()))?;
    let work = absolute(&dir.join(format!("{name}-{}", std::process::id())))?;
    std::fs::create_dir_all(&work).map_err(|e| Error::io(&work, e))?;
    // Any name does: a single source file is launched whatever its class is called.
    let (src, out) = (work.join("Extractor.java"), work.join("out.bin"));
    let body = std::fs::write(&src, source)
        .map_err(|e| Error::io(&src, e))
        .and_then(|()| {
            run_java(Command::new(absolute(java)?).current_dir(&work).arg("-cp").arg(cp).arg(&src).arg(&out))
        })
        .and_then(|()| std::fs::read(&out).map_err(|e| Error::io(&out, e)));
    let _ = std::fs::remove_dir_all(&work);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symlinks::tests::Gone;

    /// The tables come out of the installed game, complete or known by its server jar alone, the
    /// same bytes each time. Skipped without the 26.3 installation or its Java.
    #[test]
    fn tables_of_the_installed_game() {
        let Ok(install) = locate(crate::game::VERSION) else {
            eprintln!("game installation not found: test skipped");
            return;
        };
        let (Some(java), Some(client)) = (install.java.as_deref(), client_classpath(&install)) else {
            eprintln!("files of the game installation missing: test skipped");
            return;
        };
        let dir = Path::new("../../target").join(format!("rc-data-tables-{}", std::process::id()));
        let _gone = Gone(dir.clone());
        let run = |cp: &[PathBuf]| extract(java, cp, &dir, TABLES, TABLES_EXTRACTOR_SRC).expect("extraction");
        let tables = run(&client);
        assert!(tables.starts_with(&[10, 0, 0]) && tables.len() > 500_000, "{} bytes", tables.len());
        // Nothing but the answer stays.
        assert_eq!(std::fs::read_dir(&dir).expect("folder").count(), 0);
        let server = cache_root().join(crate::game::VERSION);
        match server_classpath(&server, crate::game::VERSION) {
            Ok(cp) => assert!(run(&cp) == tables, "other tables from the server jar"),
            Err(_) => eprintln!("no server jar in the cache: only the installed game checked"),
        }
    }
}
