//! The game's writes of `NVForever.ini` (#10911): the settings page's rows, the controls,
//! the page's tab, the editor's target, the photo folder.
//!
//! Each is a change of the file's text: read, changed, written whole or not at all
//! (`fnv_install::write_whole`: a file beside it, flushed to the disk, then put in its place),
//! with the home's lock held from the read to the write (`fnv_install::home_lock`), which the
//! launcher takes too. A crash, a closed console or a full disk leaves the file as it was.
//!
//! The flush waits for the disk: 2 ms on this project's solid-state drive, but 107 ms
//! (median of 60) and up to 4 s on a busy hard disk, measured 2026-12-30 with a 30 KB file.
//! So in the game ([`in_background`]) the changes go to a thread of their own, one after the
//! other in the order made, and those that wait are written together. The run's end waits
//! for them ([`finish`]). Everywhere else (tests, tools) a change is written at once.

use bevy::log::warn;
use fnv_install::home_lock::{lock_home, NoLock};
use fnv_install::{guard_write, write_whole};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a change made at once waits for the lock. Longer in tests: many of them keep an
/// INI of their own in the system's one folder for temporary files, so they share its lock,
/// and on a hard disk they were refused in turn [observed: 5 tests of `nvf-touch`,
/// 2026-12-31].
const LOCK_WAIT: Duration = Duration::from_secs(if cfg!(any(test, feature = "test-support")) { 60 } else { 1 });
/// How long the run's end waits for the changes on their way.
pub const FINISH_WAIT: Duration = Duration::from_secs(4);
/// How often a file another program has open (a virus scanner) is tried again, and how long
/// after.
const TRIES: u32 = 5;
const TRY_AGAIN: Duration = Duration::from_millis(50);

type Change = Box<dyn FnOnce(&str) -> String + Send>;

struct Job {
    path: PathBuf,
    /// What is not saved when it fails: the log's word.
    what: &'static str,
    change: Change,
}

struct Queue {
    background: bool,
    jobs: VecDeque<Job>,
    /// The thread is writing what it took.
    writing: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { background: false, jobs: VecDeque::new(), writing: false });
static MOVED: Condvar = Condvar::new();

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// From now on changes are written on a thread of their own. Without one they are written
/// at once, as before.
pub fn in_background() {
    let mut q = queue();
    if !q.background {
        match std::thread::Builder::new().name("settings file".into()).spawn(write_queued) {
            Ok(_) => q.background = true,
            Err(e) => warn!("settings: no thread to write them on ({e}): written at once"),
        }
    }
}

/// Change the INI at `path`: `change` gets its text (empty when there is none) and gives the
/// new one. An error is only told here when the change is written at once; the thread logs
/// its own, with `what`.
pub fn edit(path: &Path, what: &'static str, change: impl FnOnce(&str) -> String + Send + 'static) -> Result<(), String> {
    edit_for(LOCK_WAIT, path, what, change)
}

fn edit_for(wait: Duration, path: &Path, what: &'static str, change: impl FnOnce(&str) -> String + Send + 'static) -> Result<(), String> {
    guard_write(path, None).map_err(|e| e.to_string())?;
    let mut q = queue();
    if q.background {
        q.jobs.push_back(Job { path: path.to_path_buf(), what, change: Box::new(change) });
        MOVED.notify_all();
        return Ok(());
    }
    drop(q);
    alone_for(wait, path, || apply(path, [Box::new(change) as Change]))?
}

/// Run `f`, which reads and writes the INI at `path` itself, after the changes on their way
/// and with the home's lock held.
pub fn alone<T>(path: &Path, f: impl FnOnce() -> T) -> Result<T, String> {
    alone_for(LOCK_WAIT, path, f)
}

fn alone_for<T>(wait: Duration, path: &Path, f: impl FnOnce() -> T) -> Result<T, String> {
    let _inside = crate::waits::SETTINGS_FILE.enter();
    finish(FINISH_WAIT);
    let _lock = match lock_home(root(path), wait) {
        Ok(l) => Some(l),
        Err(NoLock::Busy) => return Err(format!("{}: {}", path.display(), NoLock::Busy)),
        Err(NoLock::Io(e)) => {
            no_lock_here(path, &e);
            None
        }
    };
    Ok(f())
}

/// Wait until the changes on their way are written, at most `wait`; whether they are.
pub fn finish(wait: Duration) -> bool {
    let start = Instant::now();
    let mut q = queue();
    while q.writing || !q.jobs.is_empty() {
        let Some(left) = wait.checked_sub(start.elapsed()).filter(|l| !l.is_zero()) else {
            drop(q);
            warn!("settings: the last changes are not written after {:.1} s", wait.as_secs_f32());
            return false;
        };
        q = MOVED.wait_timeout(q, left).unwrap_or_else(|e| e.into_inner()).0;
    }
    true
}

fn root(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// A folder that cannot be locked (a file system with no locks): written as before the game
/// took the lock, not refused.
fn no_lock_here(path: &Path, e: &std::io::Error) {
    bevy::log::debug!("settings: {} is written without the home's lock: {e}", path.display());
}

/// The thread: the changes in order, those that wait for the same file in one write.
fn write_queued() {
    loop {
        let mut q = queue();
        while q.jobs.is_empty() {
            q = MOVED.wait(q).unwrap_or_else(|e| e.into_inner());
        }
        q.writing = true;
        let path = q.jobs[0].path.clone();
        drop(q);
        // The launcher may be installing code mods: the changes wait for it, and more may
        // join them meanwhile.
        let start = Instant::now();
        let mut told = false;
        let lock = loop {
            match lock_home(root(&path), LOCK_WAIT) {
                Ok(l) => break Some(l),
                Err(NoLock::Io(e)) => {
                    no_lock_here(&path, &e);
                    break None;
                }
                Err(NoLock::Busy) if !told && start.elapsed() > LOCK_WAIT * 3 => {
                    told = true;
                    warn!("settings: {} is in use by another program (the launcher?): written when it is free", path.display());
                }
                Err(NoLock::Busy) => {}
            }
        };
        let mut q = queue();
        let same = q.jobs.iter().take_while(|j| j.path == path).count();
        let jobs: Vec<Job> = q.jobs.drain(..same).collect();
        drop(q);
        let mut what: Vec<&str> = jobs.iter().map(|j| j.what).collect();
        what.dedup();
        let done = apply(&path, jobs.into_iter().map(|j| j.change));
        drop(lock);
        if let Err(e) = done {
            warn!("{}: not saved: {e}", what.join(", "));
        }
        queue().writing = false;
        MOVED.notify_all();
    }
}

/// Read the file, change its text, write it whole. The caller holds the lock.
fn apply(path: &Path, changes: impl IntoIterator<Item = Change>) -> Result<(), String> {
    let old = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let new = changes.into_iter().fold(old.clone().unwrap_or_default(), |t, change| change(&t));
    if old.as_deref() == Some(new.as_str()) {
        return Ok(());
    }
    // One the player made read-only stays as it is: a new file in its place would not be.
    if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(format!("{}: the file is read-only", path.display()));
    }
    let root = root(path);
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut tries = 1;
    loop {
        match write_whole(path, new.as_bytes()) {
            Ok(()) => return Ok(()),
            Err(fnv_install::InstallError::Io(_, e)) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < TRIES => {
                tries += 1;
                std::thread::sleep(TRY_AGAIN);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_install::{ini_get, ini_set};

    fn home(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("nvf-ini-file-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("NVForever.ini");
        (dir, path)
    }

    /// While the launcher holds the lock the game does not read the file, so what the
    /// launcher writes in that time is still there after the game's own change.
    #[test]
    fn a_change_waits_for_the_launchers_and_is_made_on_top_of_it() {
        let (dir, path) = home("lock");
        std::fs::write(&path, "[Game]\nPath=old\n").unwrap();
        let theirs = lock_home(&dir, Duration::ZERO).unwrap();
        let ours = std::thread::spawn({
            let path = path.clone();
            move || edit(&path, "settings", |t| ini_set(t, "Settings", "lamp", "0"))
        });
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[Game]\nPath=old\n", "nothing written meanwhile");
        write_whole(&path, b"[Game]\nPath=new\n").unwrap();
        drop(theirs);
        ours.join().unwrap().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!((ini_get(&text, "Game", "Path").as_deref(), ini_get(&text, "Settings", "lamp").as_deref()), (Some("new"), Some("0")), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_lock_held_too_long_and_a_read_only_file_are_refused_and_change_nothing() {
        let (dir, path) = home("refused");
        std::fs::write(&path, "[Game]\nPath=x\n").unwrap();
        let theirs = lock_home(&dir, Duration::ZERO).unwrap();
        assert!(edit_for(Duration::from_millis(100), &path, "settings", |_| "lost".into()).is_err());
        drop(theirs);
        let set = |on: bool| {
            let mut p = std::fs::metadata(&path).unwrap().permissions();
            p.set_readonly(on);
            std::fs::set_permissions(&path, p).unwrap();
        };
        set(true);
        assert!(edit(&path, "settings", |_| "lost".into()).is_err_and(|e| e.contains("read-only")));
        assert!(edit(&path, "settings", str::to_string).is_ok(), "nothing to write");
        set(false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[Game]\nPath=x\n");
        assert!(!dir.join("NVForever.ini.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
