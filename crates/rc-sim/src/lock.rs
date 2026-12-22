//! `session.lock` lock (`anvil-world.md` § 8.1): "☃" written, forced to disk, then exclusive
//! non-blocking system lock, held until the world is fully closed.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use crate::Error;

pub struct SessionLock {
    file: File,
}

impl SessionLock {
    pub fn take(world: &Path) -> Result<SessionLock, Error> {
        let path = world.join("session.lock");
        let refused = || Error::Refused("world already open (official game, server or another instance)".into());
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| Error::io(&path, e))?;
        // Locked by another: writing fails (Windows) or the lock is refused. Opening the file
        // never fails for that (the game too reports a file that cannot be opened as an I/O
        // error, and only a lock held by someone else as "already open").
        file.try_lock().map_err(|_| refused())?;
        file.set_len(0).map_err(|e| Error::io(&path, e))?;
        file.write_all("\u{2603}".as_bytes()).map_err(|e| Error::io(&path, e))?;
        file.sync_all().map_err(|e| Error::io(&path, e))?;
        Ok(SessionLock { file })
    }

    /// World locked by someone else (world list): lock attempted then released.
    pub fn is_locked(world: &Path) -> bool {
        let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(world.join("session.lock")) else {
            return false;
        };
        match f.try_lock() {
            Ok(()) => {
                let _ = f.unlock();
                false
            }
            Err(_) => true,
        }
    }

    pub fn release(self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world folder that cannot be opened reports the I/O error; only a lock held by someone
    /// else reports "already open".
    #[test]
    fn open_failure_is_an_io_error_and_a_held_lock_is_refused() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-lock-{}", std::process::id())));
        let missing = SessionLock::take(&dir.join("absent"));
        assert!(matches!(missing, Err(Error::Io { .. })), "folder that does not exist");
        std::fs::create_dir_all(&dir).unwrap();
        let first = SessionLock::take(&dir).expect("free world");
        assert!(matches!(SessionLock::take(&dir), Err(Error::Refused(_))), "world already locked");
        assert!(SessionLock::is_locked(&dir));
        first.release();
        SessionLock::take(&dir).expect("free again").release();
    }
}
