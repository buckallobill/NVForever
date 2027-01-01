//! The home folder's lock: whoever reads `NVForever.ini`, changes it and writes it back
//! holds it meanwhile, so that the launcher, the game and a second game on the same home
//! never write over each other's change (#10911). The launcher's code-mod installs take it
//! too. It is a lock of the system on the file `.codemod-browser/lock` (the launcher's own
//! place for it since before the game took it), so it goes with the process that held it.
//! The file itself stays, on purpose: deleted while another program has it open, the next one
//! would make and lock a file of its own, and both would hold "the" lock.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::guard_write;

/// The folder of the lock's file, under the home.
pub const LOCK_DIR: &str = ".codemod-browser";
/// How often a held lock is tried again.
const AGAIN: Duration = Duration::from_millis(10);

/// The lock, held until dropped. Unlocked before the file is closed, so that a child process
/// that got a copy of the handle at that moment does not keep it [documented: Linux flock(2),
/// Rust `std::fs::File::unlock`].
#[derive(Debug)]
pub struct HomeLock(File);

impl Drop for HomeLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Why there is no lock.
#[derive(Debug)]
pub enum NoLock {
    /// Another program, or another part of this one, holds it.
    Busy,
    /// The lock's file cannot be made or locked here.
    Io(io::Error),
}

impl std::fmt::Display for NoLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoLock::Busy => write!(f, "another program is using them"),
            NoLock::Io(e) => e.fmt(f),
        }
    }
}

/// The lock of the home at `root`, tried again for `wait` while another holds it.
pub fn lock_home(root: &Path, wait: Duration) -> Result<HomeLock, NoLock> {
    let file = lock_file(root).map_err(NoLock::Io)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(HomeLock(file)),
            Err(std::fs::TryLockError::Error(e)) => return Err(NoLock::Io(e)),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() >= wait => return Err(NoLock::Busy),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(AGAIN),
        }
    }
}

fn lock_file(root: &Path) -> io::Result<File> {
    guard_write(root, None).map_err(io::Error::other)?;
    std::fs::create_dir_all(root)?;
    let dir = root.join(LOCK_DIR);
    if checked_metadata(&dir)?.is_none() {
        match std::fs::create_dir(&dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    if !checked_metadata(&dir)?.is_some_and(|m| m.is_dir()) {
        return Err(io::Error::other("Expected a directory."));
    }
    let path = dir.join("lock");
    if checked_metadata(&path)?.is_some_and(|m| !m.is_file()) {
        return Err(io::Error::other("Expected a regular file."));
    }
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)
}

/// What is at `path` (`None`: nothing), refusing a link to somewhere else.
pub fn checked_metadata(path: &Path) -> io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(data) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const REPARSE_POINT: u32 = 0x400;
                if data.file_attributes() & REPARSE_POINT != 0 {
                    return Err(io::Error::other("Refusing a filesystem reparse point."));
                }
            }
            if data.is_symlink() {
                return Err(io::Error::other("Refusing a filesystem symbolic link."));
            }
            Ok(Some(data))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holds_the_homes_lock_at_a_time() {
        let root = std::env::temp_dir().join(format!("nvf-home-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let held = lock_home(&root, Duration::ZERO).unwrap();
        assert!(matches!(lock_home(&root, Duration::from_millis(30)), Err(NoLock::Busy)));
        let theirs = std::thread::spawn({
            let root = root.clone();
            move || lock_home(&root, Duration::from_secs(20)).is_ok()
        });
        std::thread::sleep(Duration::from_millis(50));
        // A child process that got a copy of the handle at that moment does not keep it.
        let inherited = held.0.try_clone().unwrap();
        drop(held);
        assert!(theirs.join().unwrap(), "one that waits gets it when it is let go");
        assert!(lock_home(&root, Duration::ZERO).is_ok(), "and lets it go in turn");
        drop(inherited);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
